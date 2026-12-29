//! The store: memories, their embeddings, and every kind of search. One SQLite
//! file per folder; see schema/schema.sql.

use rusqlite::{Connection, OptionalExtension};
use std::path::Path;

use crate::window::Window;

/// What a search of a folder with no embeddings says, if anything. An empty folder has
/// nothing to prepare, so there is nothing to say; and where the search engine can't run,
/// or the model isn't here yet, that is what is said, by the search itself.
fn backfill_hint(memories: usize, a_backfill_cannot_help: impl FnOnce() -> bool) -> Option<&'static str> {
    (memories > 0 && !a_backfill_cannot_help()).then_some("Nothing here is embedded yet, so this goes by words. Later searches embed it, or 'geniuz backfill' now.")
}

pub struct DatabaseManager {
    pub db_path: String,
}

/// What a search found, and how the question was read.
#[derive(Default)]
pub struct Searched {
    pub entries: Vec<MemoryEntry>,
    /// True where only the question's words could be looked for: nothing here has a
    /// vector, or no model could read the question. A caller says how it searched, and
    /// a list found by words is not one found by meaning.
    pub by_words: bool,
    /// True where nothing found is close to what was asked: see [`CLOSE`].
    pub none_close: bool,
    /// How many entries, from the first, hold a word as it was typed (by words alone).
    pub typed: usize,
    /// How the question's words are spelt here.
    pub spelt: Spelt,
}

/// How a question's words are spelt in what was searched, each word as it was asked.
#[derive(Default)]
pub struct Spelt {
    /// Held as it was typed.
    typed: std::collections::HashSet<String>,
    /// Held only with other accents.
    other_accents: std::collections::HashSet<String>,
}

impl Spelt {
    fn add(&mut self, other: &Spelt) {
        self.typed.extend(other.typed.iter().cloned());
        self.other_accents.extend(other.other_accents.iter().cloned());
    }
    /// Whether a word that `one` place took for another is held by some place after all.
    fn answers(&self, one: &Spelt) -> bool {
        one.other_accents.iter().any(|w| self.typed.contains(w))
    }
}

/// Folders searched together are one search: a word that one of them holds as it was typed
/// was meant so, whatever another one holds with other accents. Each was searched knowing
/// only itself; those that took such a word for another are asked `again`, knowing of all.
/// Not where only words were looked for: there both are shown, and those that hold it as
/// typed come first ([`Searched::typed`]).
pub fn spelt_alike<F>(found: &mut [(F, Searched)], again: impl Fn(&F, &Spelt) -> Result<Searched, String>) {
    let mut all = Spelt::default();
    for (_, one) in found.iter() { all.add(&one.spelt); }
    for (folder, one) in found.iter_mut() {
        if !one.by_words && all.answers(&one.spelt) {
            // Never a search by meaning given up for one by words alone.
            if let Some(better) = again(folder, &all).ok().filter(|b| !b.by_words) { *one = better; }
        }
    }
}

/// Below this score a search's best result is said not to be close to what was asked.
/// A search ranks every memory, so it always has a nearest one, however far it is.
///
/// Measured on 24 Dec 2026 on a copy of 271 real folders (27,296 memories). Asked in the
/// folder that holds the answer, a search said that none is close 3 times of 226, all in
/// folders of one or two memories (see [`CLOSE_OF_FEW`]). Asked in a folder that holds
/// none, it said so 588 times of 858. A second set, made by someone else, gave 0 wrong of
/// 195 at this level, and 7 at 0.40.
///
/// So it is right when it speaks, and its silence means nothing: the more memories there
/// are, the nearer the nearest is to anything, and a memory on the same subject that does
/// not hold the answer scores nearly as one that does. Over all 271 folders together no
/// question scored under 0.30, answered or not, and one of 100 unanswered under this.
pub const CLOSE: f32 = 0.35;

/// The same, among fewer than four memories. There the one right answer has none beside
/// it that may score higher, and was more often far by this measure: 0.35 was wrong 5
/// times of 37 here, 0.30 3 times.
const CLOSE_OF_FEW: f32 = 0.30;

/// The level for a search that scored this many memories.
fn close_among(memories: usize) -> f32 {
    if memories < 4 { CLOSE_OF_FEW } else { CLOSE }
}

impl Searched {
    /// Whether the entry at `i` holds the question's words only with other accents, in a
    /// search by words alone: where several folders' lists are merged, those come after.
    pub fn only_other_accents(&self, i: usize) -> bool { self.by_words && i >= self.typed }

    /// The line that says so, for these results.
    pub fn none_close_line(entries: &[&MemoryEntry]) -> String {
        let nearest = entries.iter().filter_map(|e| e.score).fold(f32::MIN, f32::max);
        match entries.len() {
            1 => format!("This one isn't close to what was asked (it scores {:.3}).", nearest),
            _ => format!("None of these is close to what was asked (the nearest scores {:.3}).", nearest),
        }
    }
}

/// Escape SQLite LIKE metacharacters (`%`, `_`, and the escape char itself)
/// so a search term matches literally instead of as a wildcard pattern.
/// Callers pair this with `ESCAPE '\'` in the SQL.
fn escape_like(term: &str) -> String {
    term.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

/// A memory's gist as every reader takes it from the stored record, the column `p`:
/// the gist, else the start of the content. Geniuz writes the record as JSON holding
/// both, but a row put in by hand or carried in a folder's file may hold something
/// else, and a memory can't be removed. A record that isn't JSON, holds neither, or
/// holds a gist that isn't text reads as the start of the record itself, where an
/// error would end every listing of that folder.
fn gist_sql(p: &str, chars: usize) -> String {
    format!(
        "COALESCE(CASE WHEN json_valid({p}) THEN CAST(COALESCE(json_extract({p}, '$.gist'), \
         substr(json_extract({p}, '$.content'), 1, {chars})) AS TEXT) END, substr({p}, 1, {chars}))"
    )
}

/// A memory's content from the column `p`, as text: none when the record isn't JSON.
fn content_sql(p: &str) -> String {
    format!("CASE WHEN json_valid({p}) THEN CAST(json_extract({p}, '$.content') AS TEXT) END")
}

/// What of the record in the column `p` is embedded as the memory's body: the content, else
/// the gist, else the record itself. Older writers kept structured events with neither, and
/// those must not be counted as unembedded forever while backfill passes them by.
fn embedded_sql(p: &str) -> String {
    format!(
        "COALESCE(CASE WHEN json_valid({p}) THEN COALESCE(NULLIF(CAST(json_extract({p}, '$.content') AS TEXT), ''), \
         NULLIF(CAST(json_extract({p}, '$.gist') AS TEXT), '')) END, {p})"
    )
}

/// A column as text, whatever it holds: one record another program wrote badly must not
/// end the search of a whole folder.
fn text_at(row: &rusqlite::Row, i: usize) -> rusqlite::Result<String> {
    use rusqlite::types::ValueRef;
    Ok(match row.get_ref(i)? {
        ValueRef::Text(b) | ValueRef::Blob(b) => String::from_utf8_lossy(b).into_owned(),
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(n) => n.to_string(),
        ValueRef::Null => String::new(),
    })
}

/// The same, None where there is nothing.
fn text_or_none(row: &rusqlite::Row, i: usize) -> rusqlite::Result<Option<String>> {
    if row.get_ref(i)? == rusqlite::types::ValueRef::Null { return Ok(None); }
    text_at(row, i).map(Some)
}

/// How many memories found by keyword, but not yet embedded, get a place on a
/// page of results by meaning: every free slot, or half the page when fewer than
/// half are free, never more than matched.
///
/// A pure function so the arithmetic can be tested: `semantic_search` loads a
/// real embedding model, so it can't be. Asking for unembedded memories only
/// when slots are free would never ask in a full folder, so half the page is
/// held for them.
fn unembedded_share(limit: usize, semantic_hits: usize, unembedded_hits: usize) -> usize {
    let free = limit.saturating_sub(semantic_hits);
    free.max(limit / 2).min(unembedded_hits)
}

/// How far a memory's words can close the distance its meaning left: a memory
/// holding every telling word of the query moves half way from its meaning score to
/// 1. Chosen by measurement on a 5,595-memory folder (17 Nov 2026): of 70 top-ten
/// places over seven queries, relevant memories took 8 by meaning alone, 20 with
/// gist vectors, 35 with words at this share.
const WORD_SHARE: f32 = 0.5;

/// A memory shorter than this, in bytes, says too little for the model to place, and lies
/// near every question of one word: notes of under 5 letters averaged 0.36 against
/// unrelated ones, ordinary notes 0.15. Bytes, since a few characters of Japanese or
/// Chinese already say a sentence.
const SHORT_TEXT: usize = 12;

/// The size of a stored vector the index can use. One of another size (Ollama's
/// default model answers with 768 numbers, and was stored anyway before 5.2.0) is
/// skipped by every search, so it counts as missing: reported as not yet embedded,
/// found by its words meanwhile, and made again by backfill.
const VECTOR_BYTES: usize = crate::embedding::EMBEDDING_DIM * 4;

/// The SQL that asks whether `column` holds a vector search can use. One put in by
/// another program as text can have the right length, and search can't read it.
pub(crate) fn usable_sql(column: &str) -> String {
    format!("(typeof({column}) = 'blob' AND length({column}) = {VECTOR_BYTES})")
}

/// How long a write waits for another program's to finish.
const LOCK_PATIENCE: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a search waits for that to store a vector it has made on the way.
const FILL_LOCK_PATIENCE: std::time::Duration = std::time::Duration::from_millis(200);

/// Where the vectors of a memory's words are, and those of its gist.
const WORDS: &str = "memory_embeddings";
const GISTS: &str = "memory_gist_embeddings";

/// The note in `embedding_meta` that a folder holds vectors an embedding service made.
/// Two models put the same words in different places, so a score between one's vector and
/// the other's says little: such a folder is searched all the same, and its scores are
/// not judged (see [`CLOSE`]). Any Geniuz reads and carries the row along; those before
/// 5.4.2 wrote none.
const OF_A_SERVICE: &str = "service_vectors";

/// Whether a folder says that it holds such vectors.
fn holds_a_service_s(conn: &Connection) -> bool {
    conn.query_row("SELECT 1 FROM embedding_meta WHERE key = ?1", [OF_A_SERVICE], |_| Ok(())).is_ok()
}

/// Store a memory's vector, made by the backend called `by`. One of the wrong size is refused here, by whatever road it
/// comes: every search would pass it over, while the keep had said the memory is embedded.
fn store_vector(conn: &Connection, table: &str, uuid: &str, embedding: &[f32], by: &str) -> Result<(), String> {
    if embedding.len() != crate::embedding::EMBEDDING_DIM {
        return Err(format!("a vector of {} numbers where {} are expected", embedding.len(), crate::embedding::EMBEDDING_DIM));
    }
    // The note first: one without the vector does no harm, and the reverse would.
    if by == crate::embedding::SERVICE {
        conn.execute("INSERT OR IGNORE INTO embedding_meta (key, value) VALUES (?1, 'yes')", [OF_A_SERVICE])
            .map_err(|e| format!("Cache write failed: {}", e))?;
    }
    conn.execute(
        &format!("INSERT OR REPLACE INTO {table} (memory_uuid, embedding) VALUES (?1, ?2)"),
        rusqlite::params![uuid, crate::embedding::embedding_to_blob(embedding)],
    ).map_err(|e| format!("Cache write failed: {}", e))?;
    Ok(())
}

/// How many memories are asked about in one query: SQLite takes 32,766 values at most.
const AT_ONCE: usize = 10_000;

/// The most time one search spends making vectors for memories that have none.
pub const FILL_BUDGET: std::time::Duration = std::time::Duration::from_millis(1500);

/// The most time one search spends making gist vectors for older memories.
const GIST_FILL_BUDGET: std::time::Duration = std::time::Duration::from_millis(1500);

/// Text as word search compares it: every letter in its lower case, in any alphabet,
/// so that a word finds what holds it however either is capitalized.
///
/// SQLite can't do this itself: its LIKE, upper() and lower() fold only A to Z, so
/// "über" did not find "Über" and "москва" did not find "Москва". Both sides of a word
/// search go through this instead.
///
/// Greek's final sigma is made the ordinary one, so that a word folds the same
/// wherever it stands: "ΟΔΟΣ" alone ends in the final form, inside "ΟΔΟΣΟΥ" it doesn't.
///
/// Lower case alone is not the whole of it. A few letters have no capital of their own
/// and are written with two: "straße" is "STRASSE" in capitals, so the sharp s folds to
/// "ss". The Turkish capital İ folds to a plain i, which is what "istanbul" is typed
/// with. The long s (ſ) of old print is an s. And the joined letters a page set in type can hold (ﬁ, ﬂ and their kin) fold
/// to the letters they join.
///
/// What it does not do: an accent is part of a letter here, so "elan" does not find
/// "élan", and a letter written as two characters (a plain e followed by an accent on
/// its own) is not the same as the one written as a single character.
pub(crate) fn fold(text: &str) -> String {
    // Most of what is kept is plain English, where this is one pass over the bytes.
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        // A text with one accented word in it is still mostly plain letters.
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
            continue;
        }
        match c {
            'ς' => out.push('σ'),
            'ſ' => out.push('s'),
            'ß' | 'ẞ' => out.push_str("ss"),
            'İ' => out.push('i'),
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            'ﬅ' | 'ﬆ' => out.push_str("st"),
            // One letter at a time, so a capital sigma is the ordinary small one
            // wherever it stands.
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// A folded text (see [`fold`]) as someone types it without its accents, in the two ways
/// they do: the bare letter ("mull", "fahre") and, where a language writes it so, two
/// letters ("muell", "faehre"). Both are the text itself when it has none.
///
/// Only the accents of Latin and Greek letters, and the two dots of the Russian ё, which
/// is commonly written е. Elsewhere a mark makes another letter that nobody leaves out:
/// й is not и, が is not か, and the marks of Arabic, Hebrew and Hindi stay too.
fn without_accents(folded: &str) -> (String, String) {
    use unicode_normalization_alignments::UnicodeNormalization;
    if folded.is_ascii() {
        return (folded.to_string(), folded.to_string());
    }
    let (mut bare, mut double) = (String::with_capacity(folded.len()), String::with_capacity(folded.len()));
    let mut letter = [0u8; 4];
    // A letter and an accent that follows it as a character of its own become one first.
    for (c, _) in folded.nfc() {
        let (one, two) = match c {
            _ if c.is_ascii() => { let s: &str = c.encode_utf8(&mut letter); (s, s) }
            'ä' => ("a", "ae"),
            'ö' => ("o", "oe"),
            'ü' => ("u", "ue"),
            'å' => ("a", "aa"),
            'ø' => ("o", "oe"),
            'æ' => ("ae", "ae"),
            'œ' => ("oe", "oe"),
            'ł' => ("l", "l"),
            'đ' | 'ð' => ("d", "d"),
            'þ' => ("th", "th"),
            'ı' => ("i", "i"),
            'ё' => ("е", "е"),
            _ => {
                let mut parts = std::iter::once(c).nfd().map(|(part, _)| part);
                let base = parts.next().unwrap_or(c);
                let accents = parts.all(|p| ('\u{300}'..='\u{36f}').contains(&p));
                let base = if accents && (base.is_ascii_alphabetic() || ('α'..='ω').contains(&base)) { base } else { c };
                let s: &str = base.encode_utf8(&mut letter);
                (s, s)
            }
        };
        bare.push_str(one);
        double.push_str(two);
    }
    (bare, double)
}

/// What a memory is given for holding a query's word with other accents, where others in
/// the folder hold it as it was typed: schon is not schön. Where none does, it is most
/// likely the word that was meant, and counts in full.
const OTHER_ACCENTS: f32 = 0.5;

/// The words of a text as word search compares them: folded (see [`fold`]), split at anything
/// that isn't a letter or digit (so `belief_loop_attack` is three words), single
/// characters dropped.
///
/// An accent that stands as a character of its own (as in names of files made on a Mac)
/// is joined to its letter first: it would otherwise end the word.
fn words_of(text: &str) -> Vec<String> {
    use unicode_normalization_alignments::UnicodeNormalization;
    let mut folded = fold(text);
    if folded.contains(|c| ('\u{300}'..='\u{36f}').contains(&c)) {
        folded = folded.nfc().map(|(c, _)| c).collect();
    }
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 1)
        .map(String::from)
        .collect()
}

/// The names Geniuz has written into a store's `product` field over time.
pub const OWN_PRODUCTS: [&str; 3] = ["geniuz", "clawmark", "relay-for-claw"];

/// How the error begins when more than one memory shares the prefix asked for: the one
/// failure to look a memory up that still says the prefix leads somewhere.
pub const AMBIGUOUS_PREFIX: &str = "Ambiguous UUID prefix";

/// Where a file from before Geniuz 4.0 can be brought forward.
pub const MIGRATION_SCRIPT: &str = "schema/migrate-before-4.0.sql";

/// The schema this version creates. Every statement is `IF NOT EXISTS` or `INSERT OR
/// IGNORE`, so applying it to a store that has it changes nothing.
pub const SCHEMA: &str = include_str!("../schema/schema.sql");

/// A file from before Geniuz 4.0 (a `signals` table, or a `signal_uuid` column) is
/// refused with the way forward, not converted in place.
fn check_format(conn: &Connection, db_path: &str) -> Result<(), String> {
    // A read that fails is a refusal too: an old store must never open as an empty one.
    let has = |sql: &str| -> Result<bool, String> {
        conn.query_row(sql, [], |_| Ok(()))
            .optional()
            .map(|found| found.is_some())
            .map_err(|e| format!("Couldn't read {}: {}", db_path, e))
    };
    let old = has("SELECT 1 FROM sqlite_master WHERE type='table' AND name='signals'")?
        || has("SELECT 1 FROM pragma_table_info('memories') WHERE name='signal_uuid'")?;
    if old {
        return Err(format!(
            "{} is from a Geniuz before 4.0, which this version doesn't open. To bring it forward, \
             back it up and run {} on it (it has the steps), from the Geniuz repository.",
            db_path, MIGRATION_SCRIPT
        ));
    }
    Ok(())
}

/// Which file is at a path, as a plain file: on Mac and Linux its device and inode, so a
/// file renamed away and something else put in its place can be told apart. `None` for
/// anything else, and on Windows, where a file that is open can't be renamed.
#[derive(Debug, PartialEq, Clone, Copy)]
struct FileAt(u64, u64);

fn file_at(path: &str) -> Option<FileAt> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::symlink_metadata(path).ok().filter(|m| m.is_file())?;
        Some(FileAt(m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Opening a store updates its schema, so a store another product wrote is
/// refused before anything touches it. A file with no `_meta` is new or empty.
fn check_product(conn: &Connection, db_path: &str) -> Result<(), String> {
    let product: Option<String> = conn
        .query_row("SELECT value FROM _meta WHERE key = 'product'", [], |r| r.get(0))
        .optional()
        .unwrap_or(None);
    match product {
        Some(p) if !OWN_PRODUCTS.contains(&p.as_str()) => Err(format!(
            "{} belongs to another product ({}), so Geniuz won't open it.",
            db_path, p
        )),
        _ => Ok(()),
    }
}

impl DatabaseManager {
    /// Open a store, creating it if it doesn't exist.
    pub fn new(db_path: &str) -> Result<Self, String> {
        if let Some(parent) = Path::new(db_path).parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create directory: {}", e))?;
        }
        let conn = Connection::open(db_path)
            .map_err(|e| format!("Failed to open database: {}", e))?;
        Self::prepare(conn, db_path, None)
    }

    /// Open a store that must already exist. A folder that moved between finding
    /// its path and opening it fails here, rather than an empty store quietly
    /// appearing at the old path and taking the memory where nobody will look.
    pub fn open_existing(db_path: &str) -> Result<Self, String> {
        let opened_as = file_at(db_path);
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(db_path, flags)
            .map_err(|e| format!("Failed to open database: {}", e))?;
        Self::prepare(conn, db_path, opened_as)
    }

    /// `opened_as`: the file that was at `db_path` when it was opened, where that is
    /// known. If another program renamed it away before this connection's first read
    /// (it waits for that program to finish), the connection is refused before it
    /// writes anything: SQLite names a folder's -wal after the path it was opened by,
    /// so writing would start a second -wal at the old place, which nothing else reads.
    fn prepare(conn: Connection, db_path: &str, opened_as: Option<FileAt>) -> Result<Self, String> {
        check_product(&conn, db_path)?;
        // Files from before Geniuz 4.0 keep memories in a `signals` table. Geniuz
        // doesn't convert them on open: a script does that, run on purpose, with a
        // backup first. Refused here before anything writes to the file.
        conn.busy_timeout(std::time::Duration::from_secs(30))
            .map_err(|e| format!("Failed to set timeout: {}", e))?;
        check_format(&conn, db_path)?;
        if opened_as.is_some() && file_at(db_path) != opened_as {
            return Err(format!("{} was moved while it was being opened.", db_path));
        }
        conn.execute_batch("PRAGMA journal_mode=WAL;")
            .map_err(|e| format!("Failed to enable WAL: {}", e))?;

        // Check for existing schema
        let has_memories: bool = conn.query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='memories'",
            [], |_| Ok(true),
        ).unwrap_or(false);

        if !has_memories {
            // Fresh database: create from scratch
            let schema = SCHEMA;
            conn.execute_batch(schema)
                .map_err(|e| format!("Failed to init schema: {}", e))?;
        } else {
            // Existing database that already had `memories` on open, so the
            // branches above skipped it. schema.sql is fully idempotent (every
            // statement is `IF NOT EXISTS` / `INSERT OR IGNORE`), so
            // re-applying it here is a complete, safe migration mechanism for
            // additive schema changes (new triggers, indexes, views) — it
            // reaches installs an installer script never runs: macOS drag
            // installs, databases restored from backup or copied machines,
            // other users on a shared machine.
            //
            // Best effort and non-fatal: a migration that can refuse to open
            // a database is worse than the gap it closes. Known failure
            // modes are read-only media and a concurrent writer holding the
            // lock; either way the database still opens and works, and the
            // next successful open applies what's missing.
            let schema = SCHEMA;
            if let Err(e) = conn.execute_batch(schema) {
                eprintln!("[geniuz] Schema re-apply skipped (non-fatal): {}", e);
            }
        }

        Ok(Self { db_path: db_path.to_string() })
    }

    fn conn(&self) -> Result<Connection, String> {
        self.conn_waiting(LOCK_PATIENCE)
    }

    /// A connection that waits this long for another program's write to finish.
    fn conn_waiting(&self, patience: std::time::Duration) -> Result<Connection, String> {
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&self.db_path, flags)
            .map_err(|e| format!("Failed to open database: {}", e))?;
        conn.busy_timeout(patience)
            .map_err(|e| format!("Failed to set timeout: {}", e))?;
        Ok(conn)
    }

    // =========================================================================
    // KEEP (write)
    // =========================================================================

    /// Keep a memory, with its gist and an optional parent. Returns its short UUID.
    /// It is written first and embedded after. With no backend given, one is loaded for
    /// it, or, while the model isn't on this computer, fetched beside the caller's work.
    /// Its time is the moment it's kept: nobody chooses it (Jack, 8 Nov: "if an agent
    /// wants to say something about the past, they may do so in gist and content, but
    /// not in created_at"). Order matters more than the time.
    pub fn keep(&self, content: &str, gist: &str, parent: Option<&str>) -> Result<KeepResult, String> {
        self.keep_inner(content, gist, parent, None, None, &[])
    }

    /// Keep a memory, optionally reusing an embedding backend already loaded.
    pub fn keep_with_backend(
        &self, content: &str, gist: &str, parent: Option<&str>,
        backend: Option<&dyn crate::embedding::EmbeddingBackend>,
    ) -> Result<KeepResult, String> {
        self.keep_inner(content, gist, parent, None, backend, &[])
    }

    /// Keep a memory with images. Each is a new image (already prepared by
    /// `pictures::prepare`) or one this folder already holds, named by its ID.
    /// The memory, any new images and their links are written together or not at all.
    pub fn keep_with_images(
        &self, content: &str, gist: &str, parent: Option<&str>, attach: &[Attach],
        backend: Option<&dyn crate::embedding::EmbeddingBackend>,
    ) -> Result<KeepResult, String> {
        self.keep_inner(content, gist, parent, None, backend, attach)
    }

    /// For tests only: keep a memory with a chosen time, so windows and ordering can
    /// be tested on fixed dates. It exists only in test builds, so nothing a person,
    /// an AI or another program reaches can call it.
    #[cfg(test)]
    pub(crate) fn keep_at_for_tests(
        &self, content: &str, gist: &str, parent: Option<&str>,
        created_at: Option<&str>,
        backend: Option<&dyn crate::embedding::EmbeddingBackend>,
    ) -> Result<KeepResult, String> {
        self.keep_inner(content, gist, parent, created_at, backend, &[])
    }

    fn keep_inner(
        &self, content: &str, gist: &str, parent: Option<&str>,
        created_at: Option<&str>,
        backend: Option<&dyn crate::embedding::EmbeddingBackend>,
        attach: &[Attach],
    ) -> Result<KeepResult, String> {
        let mut kept = self.write_memory(content, gist, parent, created_at, attach)?;
        self.embed_kept(&mut kept, content, gist, backend);
        // With no backend given, whoever keeps leaves the vectors to Geniuz.
        // A service that stood in this time doesn't stop the model from being fetched.
        if backend.is_none() && crate::embedding::waiting_for_model() {
            crate::later::when_the_model_is_here((!kept.embedded).then_some(self.db_path.as_str()));
        }
        Ok(kept)
    }

    /// Write a memory, and nothing else: its words, its images and its place in a thread
    /// are in the file when this returns. Its vectors come after, from
    /// [`Self::embed_kept`]: they can wait on a model loading, a network or another
    /// program, and a memory must never be lost to any of those. Whatever ends the
    /// program between the two leaves a memory without vectors, which is found by its
    /// words, and given them by a later search or by backfill.
    pub fn keep_words(
        &self, content: &str, gist: &str, parent: Option<&str>, attach: &[Attach],
    ) -> Result<KeepResult, String> {
        self.write_memory(content, gist, parent, None, attach)
    }

    /// Give a memory just written its vectors, and note in `kept` how that went. Nothing
    /// that goes wrong here is an error: the memory is kept.
    pub fn embed_kept(
        &self, kept: &mut KeepResult, content: &str, gist: &str,
        backend: Option<&dyn crate::embedding::EmbeddingBackend>,
    ) {
        // The gist gets a vector of its own: search scores a memory by whichever of
        // the two is closer to the query. Without the body's vector there is none.
        let gist_text = crate::embedding::gist_text(gist.trim());
        // A model that loaded and refused the body says why, and is kept to be said.
        let mut by = "";
        let (body, gist, why) = match backend {
            // The model not here yet: kept without, as when none loads.
            Some(b) if !b.embeds() => (None, None, None),
            Some(b) => match b.embed(content) {
                Ok(v) => { by = b.name(); (Some(v), b.embed(&gist_text).ok(), None) }
                Err(e) => (None, None, Some(e)),
            },
            None => {
                let (body, gist, why, service) = crate::embedding::embed_pair(content, &gist_text);
                if service { by = crate::embedding::SERVICE; }
                (body, gist, why)
            }
        };
        kept.why_not_embedded = why;
        if let Some(body) = body {
            if body.len() != crate::embedding::EMBEDDING_DIM {
                kept.why_not_embedded = Some(format!("it answered with {} numbers where {} are expected", body.len(), crate::embedding::EMBEDDING_DIM));
            }
            let store = |table, vector: &[f32]| self.conn().and_then(|c| store_vector(&c, table, &kept.memory_uuid, vector, by)).is_ok();
            let stored = store(WORDS, &body);
            if let (true, Some(gist)) = (stored, gist) {
                // One that isn't stored now is made again by a search.
                let _ = store(GISTS, &gist);
            }
            kept.embedded = stored;
        }
        kept.waiting_for_model = !kept.embedded && kept.why_not_embedded.is_none() && crate::embedding::waiting_for_model();
    }

    fn write_memory(
        &self, content: &str, gist: &str, parent: Option<&str>,
        created_at: Option<&str>,
        attach: &[Attach],
    ) -> Result<KeepResult, String> {
        if attach.len() > crate::pictures::MAX_PER_MEMORY {
            return Err(format!(
                "A memory carries at most {} images; this one has {}. Keep the rest in a reply.",
                crate::pictures::MAX_PER_MEMORY, attach.len()
            ));
        }
        // An image named by its ID has to be in this folder already. Found before
        // anything is written, so a wrong ID keeps nothing.
        let mut named: Vec<Option<String>> = Vec::with_capacity(attach.len());
        for a in attach {
            named.push(match a {
                Attach::New(_) => None,
                Attach::Existing(id) => {
                    let full = self.resolve_image(id)?.ok_or_else(|| format!(
                        "No image {} in this folder. An image is shared between memories of one folder; \
                         to use it in another, keep the image there.",
                        id.trim().to_uppercase()
                    ))?;
                    // A withdrawn image has no bytes: a new memory would point at nothing.
                    let withdrawn: Option<String> = self.conn()?
                        .query_row("SELECT withdrawn_at FROM images WHERE image_uuid = ?1", [&full], |r| r.get(0))
                        .map_err(|e| format!("Failed to read image: {}", e))?;
                    if withdrawn.is_some() {
                        return Err(format!(
                            "Image {} is unavailable, so a new memory can't show it.",
                            &full[..8]
                        ));
                    }
                    Some(full)
                }
            });
        }
        if content.trim().is_empty() {
            return Err("Content cannot be empty".to_string());
        }
        // Every memory has a gist the writer chose (Jack, 8 Nov): the headline every
        // list and search shows. Spaces alone don't count.
        let gist = gist.trim();
        if gist.is_empty() {
            return Err("A memory needs a gist: one line saying what it is, for whoever finds it later.".to_string());
        }
        // Every time in the store has one shape, UTC `YYYY-MM-DD HH:MM:SS`: times are
        // compared as text, so another shape sorts and filters wrongly. Some
        // older writers stored other shapes; no more may be added.
        if let Some(t) = created_at {
            let ok = t.len() == 19
                && chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S").is_ok();
            if !ok {
                return Err(format!("A memory's time must be YYYY-MM-DD HH:MM:SS (UTC), not '{t}'"));
            }
        }

        let uuid = uuid::Uuid::new_v4().to_string().to_uppercase();
        let payload = serde_json::json!({
            "content": content.trim(),
            "gist": gist,
        });
        let payload_str = serde_json::to_string(&payload)
            .map_err(|e| format!("Failed to serialize: {}", e))?;

        // A reply goes under a memory in this same folder, or not at all: falling
        // back to a new thread would quietly drop the link that was asked for. A
        // full address is accepted, and one naming another folder is refused with
        // the reason. A blank parent, as a client sends for an optional field it
        // has no value for, is no parent, as in the dashboard and MCP recall.
        let parent_uuid = if let Some(p) = parent.map(str::trim).filter(|p| !p.is_empty()) {
            let (folder_part, memory_part) = match p.split_once(':') {
                Some((f, m)) => (Some(f.trim()), m.trim()),
                None => (None, p),
            };
            let short = |s: &str| s.chars().take(8).collect::<String>().to_uppercase();
            let elsewhere = || format!(
                "Can't reply to {}: it isn't in this folder. A reply stays in the folder of the memory it answers. \
                 To refer to a memory in another folder, put its address in the words instead.",
                p.to_uppercase()
            );
            if let Some(f) = folder_part {
                let here: Option<String> = self.conn()?
                    .query_row("SELECT value FROM _meta WHERE key = 'folder_uuid'", [], |r| r.get(0))
                    .ok();
                if here.is_some_and(|h| !h.to_uppercase().starts_with(&f.to_uppercase())) {
                    return Err(elsewhere());
                }
            }
            if memory_part.is_empty() {
                return Err(format!("The parent {} names a folder but no memory in it to reply to.", p.to_uppercase()));
            }
            // resolve_uuid takes a full 36-character ID on trust; a parent has to exist here.
            let found = self.resolve_uuid(memory_part)?.filter(|id| {
                self.conn()
                    .and_then(|c| c.query_row(
                        "SELECT 1 FROM memories WHERE memory_uuid = ?1", [id], |_| Ok(())
                    ).map_err(|e| e.to_string()))
                    .is_ok()
            });
            match found {
                Some(found) => found,
                None if folder_part.is_some() => return Err(elsewhere()),
                None => return Err(format!(
                    "No memory {} in this folder to reply to. If it's in another folder, keep this there, \
                     or put its address in the words instead.",
                    short(memory_part)
                )),
            }
        } else {
            uuid.clone()
        };

        // The write lock is taken at the start: the count below is a read, and SQLite
        // never waits for another writer when a read turns into a write.
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| format!("Failed to begin transaction: {}", e))?;
        // A file from somewhere else can carry rules of its own: a trigger that drops
        // the new row, or a column whose ON CONFLICT REPLACE removes an earlier memory
        // (no delete trigger fires for that). Either changes the count, and then the
        // keep keeps nothing. The count is all that is looked at here: a file made to
        // deceive, with its delete guard rewritten to do nothing and a trigger that
        // removes one memory as it adds another, passes. Such a file doesn't come in by
        // import (every trigger a file came with is dropped) or by `folder add` (one
        // with triggers of its own is refused), and `folder check` names a guard whose
        // words were changed.
        let count = || tx.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get::<_, i64>(0))
            .map_err(|e| format!("Failed to insert: {}", e));
        let before = count()?;
        let added = if let Some(ts) = created_at {
            tx.execute(
                "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![&uuid, &payload_str, ts, &parent_uuid],
            ).map_err(|e| format!("Failed to insert: {}", e))?
        } else {
            tx.execute(
                &format!("INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, {NOW_UTC}, ?3)"),
                rusqlite::params![&uuid, &payload_str, &parent_uuid],
            ).map_err(|e| format!("Failed to insert: {}", e))?
        };
        let there = tx.query_row("SELECT 1 FROM memories WHERE memory_uuid = ?1", [&uuid], |_| Ok(()))
            .optional()
            .map_err(|e| format!("Failed to insert: {}", e))?
            .is_some();
        if added != 1 || !there || count()? != before + 1 {
            return Err("The memory wasn't kept. This folder's file has rules Geniuz didn't write (a trigger, or a table \
                        defined its own way), and they changed what the keep wrote, so nothing was changed.".to_string());
        }
        // Images last, in the same transaction: the link needs its memory to exist.
        // The same bytes are stored once, whether they were kept before or appear
        // twice in this memory.
        let mut images: Vec<String> = Vec::new();
        for (a, named) in attach.iter().zip(named) {
            let image_uuid = match (a, named) {
                (_, Some(id)) => id,
                (Attach::New(p), None) => {
                    let had: Option<String> = tx
                        .query_row("SELECT image_uuid FROM images WHERE sha256 = ?1", [&p.sha256], |r| r.get(0))
                        .optional()
                        .map_err(|e| format!("Failed to look up image: {}", e))?;
                    match had {
                        Some(id) => id,
                        None => {
                            let id = uuid::Uuid::new_v4().to_string().to_uppercase();
                            tx.execute(
                                &format!("INSERT INTO images (image_uuid, sha256, media_type, width, height, created_at, data) \
                                          VALUES (?1, ?2, ?3, ?4, ?5, {NOW_UTC}, ?6)"),
                                rusqlite::params![&id, &p.sha256, crate::pictures::MEDIA_TYPE, p.width, p.height, &p.data],
                            ).map_err(|e| format!("Failed to keep image: {}", e))?;
                            id
                        }
                    }
                }
                (Attach::Existing(_), None) => unreachable!("an existing image is resolved above"),
            };
            if images.contains(&image_uuid) {
                continue;
            }
            tx.execute(
                "INSERT INTO memory_images (memory_uuid, image_uuid, position) VALUES (?1, ?2, ?3)",
                rusqlite::params![&uuid, &image_uuid, images.len() as i64],
            ).map_err(|e| format!("Failed to join image to memory: {}", e))?;
            images.push(image_uuid);
        }
        tx.commit().map_err(|e| format!("Failed to commit: {}", e))?;

        Ok(KeepResult {
            uuid: uuid[..8].to_string(),
            memory_uuid: uuid,
            embedded: false,
            images: images.iter().map(|i| i.chars().take(8).collect()).collect(),
            why_not_embedded: None,
            waiting_for_model: false,
        })
    }

    // =========================================================================
    // TUNE (read)
    // =========================================================================

    pub fn recent(&self, limit: usize) -> Result<Vec<MemoryEntry>, String> {
        self.recent_in(&Window::all(), limit)
    }

    /// One page of the whole folder, newest first or oldest first, `offset` memories in.
    /// The dashboard reads a folder this way so a large one (thousands of memories) is all
    /// reachable, and "oldest first" starts at the oldest, not at the newest page reversed.
    pub fn page(&self, oldest_first: bool, offset: usize, limit: usize) -> Result<Vec<MemoryEntry>, String> {
        let dir = if oldest_first { "ASC" } else { "DESC" };
        let gist = gist_sql("payload", 200);
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT memory_uuid,
                    {gist} as gist,
                    created_at, parent_uuid
             FROM memories ORDER BY created_at {dir}, rowid {dir} LIMIT ?1 OFFSET ?2"
        )).map_err(|e| format!("Query failed: {}", e))?;
        let rows = stmt.query_map(rusqlite::params![limit as i64, offset as i64], |row| {
            let uuid: String = row.get(0)?;
            let parent: Option<String> = row.get(3)?;
            let display_parent = parent.filter(|p| p != &uuid);
            Ok(MemoryEntry {
                memory_uuid: uuid, gist: text_at(row, 1)?, created_at: row.get(2)?,
                parent_uuid: display_parent, content: None, score: None,
                images: Vec::new(),
                images_unavailable: 0, replies: 0,
            })
        }).map_err(|e| format!("Query failed: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// The newest memories inside `window`, newest first.
    pub fn recent_in(&self, window: &Window, limit: usize) -> Result<Vec<MemoryEntry>, String> {
        let (cond, wparams) = window.sql("created_at", 2);
        let gist = gist_sql("payload", 200);
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT memory_uuid,
                    {gist} as gist,
                    created_at, parent_uuid
             FROM memories WHERE {cond} ORDER BY created_at DESC, rowid DESC LIMIT ?1"
        )).map_err(|e| format!("Query failed: {}", e))?;

        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(limit as i64)];
        params.extend(wparams.into_iter().map(|p| Box::new(p) as Box<dyn rusqlite::types::ToSql>));
        let rows = stmt.query_map(rusqlite::params_from_iter(params.iter()), |row| {
            let uuid: String = row.get(0)?;
            let parent: Option<String> = row.get(3)?;
            let display_parent = parent.filter(|p| p != &uuid);
            Ok(MemoryEntry {
                memory_uuid: uuid, gist: text_at(row, 1)?, created_at: row.get(2)?,
                parent_uuid: display_parent, content: None, score: None,
                images: Vec::new(),
                images_unavailable: 0, replies: 0,
            })
        }).map_err(|e| format!("Query failed: {}", e))?;

        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// Memories created after a given time, oldest first.
    pub fn since(&self, timestamp: &str, limit: usize) -> Result<Vec<MemoryEntry>, String> {
        let (gist, content) = (gist_sql("payload", 200), content_sql("payload"));
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT memory_uuid,
                    {gist} as gist,
                    created_at, parent_uuid, {content}
             FROM memories WHERE created_at > ?1 ORDER BY created_at ASC, rowid ASC LIMIT ?2"
        )).map_err(|e| format!("Query failed: {}", e))?;

        let rows = stmt.query_map(rusqlite::params![timestamp, limit as i32], |row| {
            let uuid: String = row.get(0)?;
            let parent: Option<String> = row.get(3)?;
            let display_parent = parent.filter(|p| p != &uuid);
            Ok(MemoryEntry {
                memory_uuid: uuid, gist: text_at(row, 1)?, created_at: row.get(2)?,
                parent_uuid: display_parent, content: text_or_none(row, 4)?, score: None,
                images: Vec::new(),
                images_unavailable: 0, replies: 0,
            })
        }).map_err(|e| format!("Query failed: {}", e))?;

        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// Where a memory sits in the order memories were written, (created_at, rowid):
    /// the cursor `watch` keeps. The rowid decides. A time can't be a cursor: memories
    /// written in the same second share it, and a memory copied in with its original
    /// date (from relay, or a file made before 5.0.8) is dated before memories written earlier, so "after" by
    /// time would never show it. Memories are never deleted, so each new row's rowid is
    /// higher than every earlier one's. Takes a UUID, a prefix, or an address FOLDER:MEMORY.
    pub fn position_of(&self, id: &str) -> Result<Option<(String, i64)>, String> {
        let (folder, memory) = match id.split_once(':') {
            Some((f, m)) => (Some(f.trim()), m.trim()),
            None => (None, id.trim()),
        };
        if memory.is_empty() {
            return Ok(None);
        }
        // An address names its folder: one that isn't this folder is an error that
        // says so, not "not found".
        if let Some(f) = folder.filter(|f| !f.is_empty()) {
            let here: Option<String> = self.conn()?
                .query_row("SELECT value FROM _meta WHERE key = 'folder_uuid'", [], |r| r.get(0))
                .ok();
            if here.is_some_and(|h| !h.to_uppercase().starts_with(&f.to_uppercase())) {
                return Err(format!("{} is in folder {}, not this one: watch that folder with -f {}",
                    id.to_uppercase(), f.to_uppercase(), f.to_uppercase()));
            }
        }
        // An ambiguous prefix is an error, never a guess (resolve_uuid).
        let Some(uuid) = self.resolve_uuid(memory)? else { return Ok(None) };
        let conn = self.conn()?;
        conn.query_row(
            "SELECT created_at, rowid FROM memories WHERE memory_uuid = ?1",
            rusqlite::params![uuid],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().map_err(|e| format!("Query failed: {}", e))
    }

    /// The newest memory's position, for a watch that starts "from now".
    pub fn last_position(&self) -> Result<Option<(String, i64)>, String> {
        let conn = self.conn()?;
        conn.query_row(
            "SELECT created_at, rowid FROM memories ORDER BY rowid DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().map_err(|e| format!("Query failed: {}", e))
    }

    /// Memories written after a position, in the order they were written, each with
    /// its own position.
    pub fn after(&self, pos: &(String, i64), limit: usize) -> Result<Vec<((String, i64), MemoryEntry)>, String> {
        let (gist, content) = (gist_sql("payload", 200), content_sql("payload"));
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT memory_uuid,
                    {gist} as gist,
                    created_at, parent_uuid, {content}, rowid
             FROM memories
             WHERE rowid > ?2
             ORDER BY rowid ASC LIMIT ?3"
        )).map_err(|e| format!("Query failed: {}", e))?;
        let rows = stmt.query_map(rusqlite::params![pos.0, pos.1, limit as i64], |row| {
            let uuid: String = row.get(0)?;
            let parent: Option<String> = row.get(3)?;
            let created_at: String = row.get(2)?;
            let rowid: i64 = row.get(5)?;
            Ok(((created_at.clone(), rowid), MemoryEntry {
                memory_uuid: uuid.clone(), gist: text_at(row, 1)?, created_at,
                parent_uuid: parent.filter(|p| p != &uuid), content: text_or_none(row, 4)?, score: None,
                images: Vec::new(),
                images_unavailable: 0, replies: 0,
            }))
        }).map_err(|e| format!("Query failed: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// Direct retrieval by UUID prefix (e.g. 8-char display form) or full 36-char UUID.
    /// Returns the matching MemoryEntry, or None if no memory matches. Case-insensitive
    /// on the input; memories store UUIDs uppercase. Used by `recall` to short-circuit
    /// UUID-shaped queries before falling through to semantic search — a UUID-shaped
    /// query has no useful semantic content to embed, so treating it as a lookup key
    /// is the honest thing to do. An ambiguous prefix is an error, never a guess
    /// (resolve_uuid).
    pub fn get_by_uuid_prefix(&self, prefix: &str) -> Result<Option<MemoryEntry>, String> {
        let Some(full) = self.resolve_uuid(prefix)? else { return Ok(None) };
        let (gist, content) = (gist_sql("payload", 200), content_sql("payload"));
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT memory_uuid,
                    {gist} as gist,
                    created_at, parent_uuid, {content}
             FROM memories WHERE memory_uuid = ?1 COLLATE NOCASE LIMIT 1"
        )).map_err(|e| format!("Query failed: {}", e))?;

        let mut rows = stmt.query(rusqlite::params![full])
            .map_err(|e| format!("Query failed: {}", e))?;
        if let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let uuid: String = row.get(0).map_err(|e| e.to_string())?;
            let parent: Option<String> = row.get(3).map_err(|e| e.to_string())?;
            let display_parent = parent.filter(|p| p != &uuid);
            Ok(Some(MemoryEntry {
                memory_uuid: uuid,
                gist: text_at(row, 1).map_err(|e| e.to_string())?,
                created_at: row.get(2).map_err(|e| e.to_string())?,
                parent_uuid: display_parent,
                content: text_or_none(row, 4).map_err(|e| e.to_string())?,
                score: None,
                images: Vec::new(),
                images_unavailable: 0, replies: 0,
            }))
        } else {
            Ok(None)
        }
    }

    /// One memory exactly as its row holds it, by its full ID: its parent as stored (a
    /// root may be its own parent, or have none), its time as written, and its payload
    /// as text, not read as JSON, so keys Geniuz doesn't know are kept. Also whether it
    /// has the vector for its words and the one for its gist that search by meaning
    /// uses. None when no memory has that ID.
    pub fn stored(&self, memory_uuid: &str) -> Result<Option<Stored>, String> {
        let conn = self.conn()?;
        let row = conn.query_row(
            "SELECT memory_uuid, parent_uuid, created_at, payload FROM memories WHERE memory_uuid = ?1",
            rusqlite::params![memory_uuid],
            |r| {
                let text = |i: usize| -> rusqlite::Result<String> {
                    Ok(match r.get_ref(i)? {
                        rusqlite::types::ValueRef::Null => String::new(),
                        rusqlite::types::ValueRef::Integer(n) => n.to_string(),
                        rusqlite::types::ValueRef::Real(x) => x.to_string(),
                        rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => String::from_utf8_lossy(b).into_owned(),
                    })
                };
                Ok((text(0)?, r.get::<_, Option<String>>(1)?, text(2)?, text(3)?))
            },
        ).optional().map_err(|e| format!("Query failed: {}", e))?;
        let Some((memory_uuid, parent_uuid, created_at, payload)) = row else { return Ok(None) };
        // A folder from before gist vectors has no table for them: none.
        let has = |table: &str| -> Result<bool, String> {
            match conn.query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE memory_uuid = ?1 AND {})", usable_sql("embedding")),
                rusqlite::params![memory_uuid], |r| r.get(0),
            ) {
                Ok(b) => Ok(b),
                Err(e) if e.to_string().contains("no such table") => Ok(false),
                Err(e) => Err(format!("Query failed: {}", e)),
            }
        };
        let (words_embedded, gist_embedded) = (has("memory_embeddings")?, has("memory_gist_embeddings")?);
        Ok(Some(Stored { memory_uuid, parent_uuid, created_at, payload, words_embedded, gist_embedded }))
    }

    /// When a memory was kept, by UUID prefix.
    pub fn memory_timestamp(&self, uuid_prefix: &str) -> Result<Option<String>, String> {
        let conn = self.conn()?;
        conn.query_row(
            "SELECT created_at FROM memories WHERE memory_uuid LIKE ?1 LIMIT 1",
            rusqlite::params![format!("{}%", uuid_prefix.to_uppercase())],
            |row| row.get(0),
        ).optional().map_err(|e| format!("Query failed: {}", e))
    }

    pub fn keyword_search(&self, query: &str, limit: usize) -> Result<Vec<MemoryEntry>, String> {
        self.keyword_search_in(query, &Window::all(), limit)
    }

    /// Keyword search inside `window`, newest first: those that hold a word as it was typed,
    /// and after them those that hold one only with other accents.
    pub fn keyword_search_in(&self, query: &str, window: &Window, limit: usize) -> Result<Vec<MemoryEntry>, String> {
        self.keyword_search_knowing(query, window, limit, &Spelt::default()).map(|found| found.entries)
    }

    /// The same, told how the words are spelt in other folders searched with this one.
    pub fn keyword_search_knowing(&self, query: &str, window: &Window, limit: usize, known: &Spelt) -> Result<Searched, String> {
        if query.trim().is_empty() {
            return Ok(Searched { entries: self.recent_in(window, limit)?, by_words: true, ..Searched::default() });
        }
        let (entries, spelt, typed) = self.holding_any(query, window, limit, known, false)?;
        Ok(Searched { entries, by_words: true, none_close: false, spelt, typed })
    }

    /// The memories inside `window` that hold any of the query's words, those that hold one as
    /// typed before those that hold one only with other accents, each newest first, and
    /// how they are spelt there; with `waiting`, only of those that have no vector. A word
    /// is looked for anywhere in what was kept, the gist and the content, in any capitals,
    /// and nothing in it is a wildcard. (Not in the stored record: every record holds the
    /// keys "gist" and "content", so "is" or "on" would match them all.)
    fn holding_any(&self, query: &str, window: &Window, limit: usize, known: &Spelt, waiting: bool) -> Result<(Vec<MemoryEntry>, Spelt, usize), String> {
        let mut terms: Vec<String> = query.split_whitespace().map(fold).collect();
        terms.sort();
        terms.dedup();
        let (wcond, wparams) = window.sql("m.created_at", 1);
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT m.rowid, COALESCE(json_extract(m.payload, '$.gist'), '') || char(10) || COALESCE(json_extract(m.payload, '$.content'), '')
             FROM memories m {} WHERE {} json_valid(m.payload) AND {wcond} ORDER BY m.created_at DESC, m.rowid DESC",
            if waiting { "LEFT JOIN memory_embeddings e ON e.memory_uuid = m.memory_uuid" } else { "" },
            if waiting { format!("NOT {} AND", usable_sql("e.embedding")) } else { String::new() },
        )).map_err(|e| format!("Query failed: {}", e))?;
        // Each word with the two ways it is typed without its accents. One that another folder
        // holds as typed was meant so, and isn't looked for otherwise.
        let mut as_typed: Vec<bool> = terms.iter().map(|t| known.typed.contains(t)).collect();
        let forms: Vec<Option<[String; 2]>> = terms.iter().map(|t| (!known.typed.contains(t)).then(|| without_accents(t).into())).collect();
        let any_accented = terms.iter().any(|t| !t.is_ascii());
        // "à" without its accent is a letter that nearly every memory has, and "für" is in
        // "further": a form of fewer than four letters is a word of its own, and one of a
        // single letter is none.
        let holds = |text: &str, form: &str| match form.chars().count() {
            0 | 1 => false,
            2 | 3 => text.split(|c: char| !c.is_alphanumeric()).any(|w| w == form),
            _ => text.contains(form),
        };
        let mut spelt = Spelt::default();
        // The two halves of the page, and which words the second holds.
        let (mut typed, mut otherwise): (Vec<i64>, Vec<i64>) = Default::default();
        let mut only_otherwise = vec![false; terms.len()];
        let mut rows = stmt.query(rusqlite::params_from_iter(wparams.iter())).map_err(|e| format!("Query failed: {}", e))?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            // Nothing more to learn, and the page is full.
            let full = typed.len() >= limit;
            if full && as_typed.iter().all(|&t| t) { break; }
            let folded = fold(&text_at(row, 1).map_err(|e| e.to_string())?);
            let rowid = row.get(0).map_err(|e| e.to_string())?;
            let mut held = false;
            for (i, t) in terms.iter().enumerate() {
                if folded.contains(t.as_str()) {
                    (held, as_typed[i]) = (true, true);
                    if !spelt.typed.contains(t) { spelt.typed.insert(t.clone()); }
                }
            }
            if held {
                if !full { typed.push(rowid); }
                continue;
            }
            if !any_accented && folded.is_ascii() { continue; }
            // Looked at while there is room for it, or while a word isn't seen as typed.
            let room = !full && otherwise.len() < limit;
            if !room && as_typed.iter().all(|&t| t) { continue; }
            let (bare, double) = without_accents(&folded);
            let mut any = false;
            for (i, form) in forms.iter().enumerate() {
                let Some(form) = form else { continue };
                if form.iter().any(|f| holds(&bare, f) || holds(&double, f)) { (any, only_otherwise[i]) = (true, true); }
            }
            if any && room { otherwise.push(rowid); }
        }
        for (i, t) in terms.iter().enumerate() {
            if only_otherwise[i] && !as_typed[i] { spelt.other_accents.insert(t.clone()); }
        }
        let mut read = conn.prepare(&format!("SELECT memory_uuid, {}, created_at, parent_uuid FROM memories WHERE rowid = ?1", gist_sql("payload", 200)))
            .map_err(|e| format!("Query failed: {}", e))?;
        let mut out = Vec::new();
        let first = typed.len();
        for rowid in typed.into_iter().chain(otherwise).take(limit) {
            let entry = read.query_row([rowid], |row| {
                let uuid: String = row.get(0)?;
                let parent: Option<String> = row.get(3)?;
                Ok(MemoryEntry {
                    parent_uuid: parent.filter(|p| p != &uuid),
                    memory_uuid: uuid, gist: text_at(row, 1)?, created_at: row.get(2)?,
                    content: None, score: None,
                    images: Vec::new(),
                    images_unavailable: 0, replies: 0,
                })
            }).optional().map_err(|e| e.to_string())?;
            out.extend(entry);
        }
        Ok((out, spelt, first))
    }

    pub fn semantic_search(&self, query: &str, limit: usize) -> Result<Vec<MemoryEntry>, String> {
        self.semantic_search_in(query, &Window::all(), limit)
    }

    /// Semantic search inside `window`. The cache is narrowed to the window
    /// BEFORE ranking: ranking all of time and filtering after would hand back
    /// the top `limit` of all time, of which a recent window usually holds none.
    pub fn semantic_search_in(&self, query: &str, window: &Window, limit: usize) -> Result<Vec<MemoryEntry>, String> {
        self.semantic_search_with(query, window, limit, None)
    }

    /// [`Self::semantic_search_in`] with the query embedded by `backend`
    /// (tests pass a deterministic one; `None` is the production backend).
    /// Searching many folders passes one, so the model loads only once.
    pub fn semantic_search_with(
        &self, query: &str, window: &Window, limit: usize,
        backend: Option<&dyn crate::embedding::EmbeddingBackend>,
    ) -> Result<Vec<MemoryEntry>, String> {
        self.search(query, window, limit, backend).map(|found| found.entries)
    }

    /// [`Self::semantic_search_with`], with how the question was read.
    pub fn search(
        &self, query: &str, window: &Window, limit: usize,
        backend: Option<&dyn crate::embedding::EmbeddingBackend>,
    ) -> Result<Searched, String> {
        self.search_filling(query, window, limit, backend, FILL_BUDGET)
    }

    /// [`Self::search`], spending at most `fill` on vectors for memories that have none:
    /// for a search of many folders, which share one allowance ([`FILL_BUDGET`]).
    pub fn search_filling(
        &self, query: &str, window: &Window, limit: usize,
        backend: Option<&dyn crate::embedding::EmbeddingBackend>, fill: std::time::Duration,
    ) -> Result<Searched, String> {
        self.search_knowing(query, window, limit, backend, Some(fill), &Spelt::default())
    }

    /// The same, told how the question's words are spelt in other folders searched with
    /// this one (see [`spelt_alike`]). With no `fill`, no vector at all is made on the way:
    /// the search that came first has made what it had time for.
    pub fn search_knowing(
        &self, query: &str, window: &Window, limit: usize,
        backend: Option<&dyn crate::embedding::EmbeddingBackend>, fill: Option<std::time::Duration>, known: &Spelt,
    ) -> Result<Searched, String> {
        // Memories kept before the model came, or while it couldn't load, get their
        // vectors here, so nobody has to run a backfill for them to be found by meaning.
        let made;
        let backend = match backend {
            None if fill.is_some_and(|f| !f.is_zero()) && self.unembedded_count().unwrap_or(0) > 0 => {
                made = crate::embedding::create_backend().ok();
                made.as_deref()
            }
            given => given,
        };
        if let Some(b) = backend {
            self.fill_in(b, fill.unwrap_or_default());
        }
        let words_only = || self.keyword_search_knowing(query, window, limit, known);
        let cached = self.get_cached_embeddings()?;
        if cached.is_empty() {
            if let Some(hint) = backfill_hint(self.count().unwrap_or(0), || crate::embedding::meaning_cannot_run().is_some() || crate::embedding::waiting_for_model()) {
                eprintln!("[geniuz] {}", hint);
            }
            return words_only();
        }
        let cached: Vec<_> = cached.into_iter().filter(|c| window.contains(&c.created_at)).collect();

        // One search, two readings of the query (Jack, 17 Nov 2026: "don't make the
        // user (nor the agent) choose between semantic and key word"). By meaning:
        // each memory scored by its body's vector or its gist's, whichever is closer.
        // By words: how much of the query's wording the memory holds, rare words
        // counting more. One score comes of the two, so results from several folders
        // can still be compared: the words close part of the distance meaning left,
        //     score = 1 - (1 - meaning) * (1 - WORD_SHARE * words)
        // A memory holding none of the words keeps its meaning score unchanged.
        //
        // Every cached memory in the window is scored, not only the top `limit`:
        // a memory that names the query's proper name may sit far down, and
        // still needs its score to order the name hits.
        let (words, spelt) = self.word_cover(query, window, known).unwrap_or_default();
        // The level was measured with the built-in model: a question or a memory that
        // another one read scores on a footing of its own.
        let mut measured = true;
        // How near each is with nothing taken off for being short: that puts it lower in
        // the list, and doesn't make it far. "gym at 7" answers "exercise".
        let mut near: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
        let mut ranked: Vec<crate::embedding::ScoredMemory> = if cached.is_empty() {
            Vec::new()
        } else {
            // With no way to read the query by meaning, it is still read by its words:
            // a search answers with what it can find, never with only an error. A
            // computer already told its engine can't run is not told again each search.
            let by_words = |why: String| {
                if crate::embedding::meaning_cannot_run().is_none() {
                    eprintln!("[geniuz] {} Showing word matches.", why.trim_end_matches('.').to_string() + ".");
                }
                words_only()
            };
            let made;
            let be: &dyn crate::embedding::EmbeddingBackend = match backend {
                Some(b) => b,
                None => match crate::embedding::search_backend(query) {
                    Ok(b) => { made = b; made.as_ref() }
                    Err(why) => return by_words(why),
                },
            };
            let q = match be.embed(query) {
                Ok(q) => q,
                Err(why) => return by_words(why),
            };
            // Asked for once it has answered: until then it may not have been chosen.
            measured = be.name() != crate::embedding::SERVICE && !self.conn().is_ok_and(|c| holds_a_service_s(&c));
            let gists = self.gist_vectors(be, window, if fill.is_some() { GIST_FILL_BUDGET } else { std::time::Duration::ZERO });
            let one_word_held = !words.is_empty() && words_of(query).len() == 1;
            let mut in_the_way = std::collections::HashSet::new();
            let mut scored: Vec<crate::embedding::ScoredMemory> = cached.into_iter().map(|c| {
                let body = crate::embedding::cosine_similarity(&q, &c.embedding);
                let gist = gists.get(&c.memory_uuid).map(|g| crate::embedding::cosine_similarity(&q, g));
                let held = words.get(&c.memory_uuid).copied().unwrap_or(0.0);
                let with_words = |meaning: f32| 1.0 - (1.0 - meaning) * (1.0 - WORD_SHARE * held);
                near.insert(c.memory_uuid.clone(), with_words(gist.map_or(body, |g| body.max(g))));
                // Short as a whole, since a title of a word stands over a note that says
                // more; and not itself one that holds the word.
                if one_word_held && held == 0.0 && c.bytes.max(c.gist.trim().len()) < SHORT_TEXT { in_the_way.insert(c.memory_uuid.clone()); }
                let score = with_words(gist.map_or(body, |g| body.max(g)));
                crate::embedding::ScoredMemory { memory_uuid: c.memory_uuid, gist: c.gist, created_at: c.created_at, score }
            }).collect();
            // A short note goes behind the last one that holds the word, and no further.
            if !in_the_way.is_empty() {
                let last = scored.iter().filter(|m| words.contains_key(&m.memory_uuid)).map(|m| m.score).fold(f32::INFINITY, f32::min);
                for m in scored.iter_mut().filter(|m| in_the_way.contains(&m.memory_uuid)) { m.score = m.score.min(last - 0.001); }
            }
            scored.sort_by(|a, b| {
                b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal)
                    .then(b.created_at.cmp(&a.created_at))
                    .then(a.memory_uuid.cmp(&b.memory_uuid))
            });
            scored
        };
        let scores: std::collections::HashMap<String, f32> =
            ranked.iter().map(|r| (r.memory_uuid.clone(), r.score)).collect();
        ranked.truncate(limit);
        let mut results: Vec<MemoryEntry> = ranked
            .into_iter().map(|r| MemoryEntry {
                memory_uuid: r.memory_uuid, gist: r.gist, created_at: r.created_at,
                parent_uuid: None, content: None, score: Some(r.score),
                images: Vec::new(),
                images_unavailable: 0, replies: 0,
            }).collect();

        // The embedding cache carries no lineage, so semantic hits came back
        // unthreaded while recent and keyword showed `<- PARENT`. Fill it in
        // with the same root rule as the other readers (self-parent = root).
        {
            let conn = self.conn()?;
            let mut stmt = conn
                .prepare("SELECT parent_uuid FROM memories WHERE memory_uuid = ?1")
                .map_err(|e| format!("Query failed: {}", e))?;
            for e in results.iter_mut() {
                let parent: Option<String> = stmt
                    .query_row([&e.memory_uuid], |row| row.get(0))
                    .optional()
                    .map_err(|err| format!("Query failed: {}", err))?
                    .flatten();
                e.parent_uuid = parent.filter(|p| p != &e.memory_uuid);
            }
        }

        // A partial embedding failure (ONNX/Ollama down for one write) must not
        // make that memory invisible: it's absent from the cache, not from the
        // corpus.
        //
        // Look every time, not only when semantic left slots free. Ranking is
        // unthresholded, so semantic returns exactly min(cached_count, limit) —
        // meaning in any folder holding more embedded memories than `limit`,
        // a "fill the leftovers" gate never fires at all. That populated
        // folder is precisely the case this exists to protect.
        //
        // Unembedded memories are invisible to the ranker rather than ranked
        // low, so there is no honest way to score them against cosine hits.
        // They get a bounded share of the page instead of competing for it:
        // whatever slots are free, and at least half the page when none are,
        // capped by how many actually matched. Semantic still leads. At
        // limit 1 the share is zero and the single best cosine hit wins,
        // which is the right answer when the caller asked for exactly one.
        let mut everywhere = Spelt::default();
        everywhere.add(known);
        everywhere.add(&spelt);
        if let Ok(unembedded) = self.keyword_search_unembedded(query, window, limit, &everywhere) {
            let take = unembedded_share(limit, results.len(), unembedded.len());
            if take > 0 {
                results.truncate(limit.saturating_sub(take));
                results.extend(unembedded.into_iter().take(take));
            }
        }

        // Search feature 3: proper names in the query ("Cubic", or anything
        // quoted) are not meanings. Memories holding them verbatim come first
        // (more names first, then by meaning, then newest), whether or not
        // meaning alone would have reached them; meaning fills the rest.
        let names = crate::dig::names(query);
        let mut holds_a_name = false;
        if !names.is_empty() {
            let mut named = self.name_hits(&names, window)?;
            for (e, _) in named.iter_mut() {
                e.score = scores.get(&e.memory_uuid).copied();
            }
            holds_a_name = !named.is_empty();
            named.sort_by(|(a, an), (b, bn)| {
                bn.cmp(an)
                    .then(b.score.unwrap_or(-1.0).partial_cmp(&a.score.unwrap_or(-1.0)).unwrap_or(std::cmp::Ordering::Equal))
                    .then(b.created_at.cmp(&a.created_at))
            });
            let mut merged: Vec<MemoryEntry> = named.into_iter().map(|(e, _)| e).take(limit).collect();
            for e in results {
                if merged.len() >= limit { break; }
                if !merged.iter().any(|m| m.memory_uuid == e.memory_uuid) {
                    merged.push(e);
                }
            }
            results = merged;
        }

        // Said only of results every one of which was scored: one that holds a name asked
        // for, or was found by its words for want of a vector, may be the very one. Nor
        // while something near lies below this page, put there for being short.
        let none_close = measured && !holds_a_name && !results.is_empty()
            && results.iter().all(|e| near.contains_key(&e.memory_uuid))
            && near.values().all(|&s| s < close_among(scores.len()));
        Ok(Searched { entries: results, by_words: false, none_close, spelt, typed: 0 })
    }

    /// How much of the query's wording each memory inside `window` holds, from just
    /// above 0 to 1, by memory ID; a memory holding none of it is left out. Each
    /// query word counts by how rare it is in this folder, so 1 means every telling
    /// word is there. A word in more than half the folder's memories tells nothing
    /// and is left out, which also drops "the" and its like in any language
    /// without a list. Words are compared whole: "review" is not "reviewers". A word held
    /// with other accents than it was typed with counts too (see [`OTHER_ACCENTS`]).
    fn word_cover(&self, query: &str, window: &Window, known: &Spelt) -> Result<(std::collections::HashMap<String, f32>, Spelt), String> {
        let mut terms = words_of(query);
        terms.sort();
        terms.dedup();
        let (mut out, mut spelt) = (std::collections::HashMap::new(), Spelt::default());
        if terms.is_empty() { return Ok((out, spelt)); }
        let (wcond, wparams) = window.sql("created_at", 1);
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT memory_uuid,
                    COALESCE(json_extract(payload, '$.gist'), '') || char(10) ||
                    COALESCE(json_extract(payload, '$.content'), '')
               FROM memories WHERE json_valid(payload) AND {wcond}"
        )).map_err(|e| format!("Query failed: {}", e))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(wparams.iter()))
            .map_err(|e| format!("Query failed: {}", e))?;
        // The terms by how they are typed without accents. A plain word can only be one of
        // these if some term has accents, so most folders are read as fast as before.
        let mut unaccented: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
        for (i, t) in terms.iter().enumerate() {
            let (bare, double) = without_accents(t);
            if double != bare { unaccented.entry(double).or_default().push(i); }
            unaccented.entry(bare).or_default().push(i);
        }
        let any_accented = terms.iter().any(|t| !t.is_ascii());
        // Per memory that holds any query word: which ones, and whether as typed.
        #[derive(Clone, Copy, PartialEq, PartialOrd)]
        enum Held { Not, WithOtherAccents, AsTyped }
        let mut holding: Vec<(String, Vec<Held>)> = Vec::new();
        // How many hold each: as typed, else with other accents.
        let (mut typed_by, mut other_by) = (vec![0usize; terms.len()], vec![0usize; terms.len()]);
        let mut n = 0usize;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            n += 1;
            let text = text_at(row, 1).map_err(|e| e.to_string())?;
            let mut has = vec![Held::Not; terms.len()];
            for w in words_of(&text) {
                if let Ok(i) = terms.binary_search(&w) { has[i] = Held::AsTyped; }
                if w.is_ascii() && !any_accented { continue; }
                let (bare, double) = without_accents(&w);
                for &i in [&bare, &double].into_iter().filter_map(|form| unaccented.get(form)).flatten() {
                    if has[i] < Held::WithOtherAccents { has[i] = Held::WithOtherAccents; }
                }
            }
            if has.iter().any(|&h| h != Held::Not) {
                for (i, &h) in has.iter().enumerate() {
                    match h {
                        Held::Not => {}
                        Held::WithOtherAccents => other_by[i] += 1,
                        Held::AsTyped => typed_by[i] += 1,
                    }
                }
                holding.push((row.get(0).map_err(|e| e.to_string())?, has));
            }
        }
        // By how many each word is held, and what holding it with other accents counts for.
        // One held as typed is weighed by those that hold it so: its like must not make it
        // common.
        let counts: Vec<(usize, f32)> = terms.iter().enumerate().map(|(i, t)| {
            if typed_by[i] > 0 {
                spelt.typed.insert(t.clone());
                (typed_by[i], OTHER_ACCENTS)
            } else if other_by[i] > 0 {
                spelt.other_accents.insert(t.clone());
                (other_by[i], if known.typed.contains(t) { OTHER_ACCENTS } else { 1.0 })
            } else {
                (0, 0.0)
            }
        }).collect();
        let weight: Vec<f32> = counts.iter().map(|&(held, ..)| {
            if held == 0 || (n >= 10 && held * 2 > n) { return 0.0; }
            ((n as f32 - held as f32 + 0.5) / (held as f32 + 0.5) + 1.0).ln()
        }).collect();
        // A query word no memory holds still counts in the whole: holding the rest
        // is not holding everything. It weighs as the rarest word could.
        let rarest = ((n as f32 + 0.5) / 0.5 + 1.0).ln();
        let whole: f32 = counts.iter().zip(&weight).map(|(&(held, ..), &w)| if held == 0 { rarest } else { w }).sum();
        if whole <= 0.0 { return Ok((out, spelt)); }
        for (id, has) in holding {
            let got: f32 = has.iter().zip(&weight).zip(&counts).map(|((&h, &w), &(_, other_accents))| w * match h {
                Held::Not => 0.0,
                Held::WithOtherAccents => other_accents,
                Held::AsTyped => 1.0,
            }).sum();
            if got > 0.0 { out.insert(id, got / whole); }
        }
        Ok((out, spelt))
    }

    /// Give memories without a vector theirs, newest first, for at most `budget`. Stops at
    /// the first that fails: a model that isn't here, or a folder that can't be written to,
    /// fails them all. Nothing here can fail its caller.
    pub fn fill_in(&self, backend: &dyn crate::embedding::EmbeddingBackend, budget: std::time::Duration) {
        // Only with the built-in model: a service that stands in for it is sent what is
        // being kept or asked, never memories kept before.
        if budget.is_zero() || self.unembedded_count().unwrap_or(0) == 0 || !backend.embeds() || backend.name() == crate::embedding::SERVICE {
            return;
        }
        // Whoever has a budget is waiting for an answer, and the vectors can wait: beside a
        // program that is writing, they are left for another time. Without one this can go
        // on for minutes, and Windows doesn't let a folder be moved or archived while a
        // file in it is open: so the file is open only while a vector is stored.
        let held = if budget == std::time::Duration::MAX { None } else {
            let Ok(conn) = self.conn_waiting(FILL_LOCK_PATIENCE) else { return };
            Some(conn)
        };
        let store = |table, id: &str, vector: &[f32]| match &held {
            Some(conn) => store_vector(conn, table, id, vector, backend.name()),
            None => store_vector(&self.conn()?, table, id, vector, backend.name()),
        };
        let started = std::time::Instant::now();
        for (id, content) in self.unembedded_memories().unwrap_or_default() {
            if started.elapsed() > budget { return; }
            let Ok(v) = backend.embed(&content) else { return };
            if store(WORDS, &id, &v).is_err() { return; }
        }
        for (id, gist) in self.ungisted_memories().unwrap_or_default() {
            if started.elapsed() > budget { return; }
            let Ok(v) = backend.embed(&crate::embedding::gist_text(&gist)) else { return };
            if store(GISTS, &id, &v).is_err() { return; }
        }
    }

    /// Every gist's vector, by memory ID. Memories kept before 5.1.6 have none, so
    /// some are made here on each search, newest first, for at most `budget`; a large old folder is complete after a few searches, or at once with
    /// `geniuz backfill`. Nothing here can fail a search: a folder that can't be
    /// written to is searched with the vectors it has.
    fn gist_vectors(&self, backend: &dyn crate::embedding::EmbeddingBackend, window: &Window, budget: std::time::Duration) -> std::collections::HashMap<String, Vec<f32>> {
        let mut out = std::collections::HashMap::new();
        let Ok(conn) = self.conn() else { return out };
        if let Ok(mut stmt) = conn.prepare("SELECT memory_uuid, embedding FROM memory_gist_embeddings") {
            if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))) {
                for (id, blob) in rows.flatten() {
                    if let Ok(v) = crate::embedding::blob_to_embedding(&blob) { out.insert(id, v); }
                }
            }
        }
        // Those inside the window being searched come first: a search of last
        // spring must not spend its time on this week's memories.
        let mut missing = self.ungisted_in_order().unwrap_or_default();
        missing.sort_by_key(|(_, _, at)| !window.contains(at));
        if missing.is_empty() || budget.is_zero() { return out; }
        let Ok(writing) = self.conn_waiting(FILL_LOCK_PATIENCE) else { return out };
        let started = std::time::Instant::now();
        for (id, gist, _) in missing {
            if started.elapsed() > budget { break; }
            let Ok(v) = backend.embed(&crate::embedding::gist_text(&gist)) else { break };
            if store_vector(&writing, GISTS, &id, &v, backend.name()).is_err() { break; }
            out.insert(id, v);
        }
        out
    }

    /// Make every vector this folder lacks: bodies never embedded (kept while the
    /// model was unavailable) and gists from before 5.1.6. Returns how many bodies
    /// and gists were made, and how many failed. `backend` is asked for only if
    /// there is work, so a complete folder never loads the model.
    pub fn backfill(
        &self, backend: &mut dyn FnMut() -> Result<std::rc::Rc<dyn crate::embedding::EmbeddingBackend>, String>,
    ) -> Result<(usize, usize, usize), String> {
        self.backfill_with_reason(backend).map(|(bodies, gists, failed, _)| (bodies, gists, failed))
    }

    /// [`Self::backfill`], with the reason the first failure gave, so it can be said: a
    /// model that loads and then refuses every text fails each one the same way.
    pub fn backfill_with_reason(
        &self, backend: &mut dyn FnMut() -> Result<std::rc::Rc<dyn crate::embedding::EmbeddingBackend>, String>,
    ) -> Result<(usize, usize, usize, Option<String>), String> {
        let bodies = self.unembedded_memories()?;
        let (mut made_bodies, mut made_gists, mut failed) = (0, 0, 0);
        let mut why: Option<String> = None;
        if !bodies.is_empty() {
            let be = backend()?;
            let _ = self.set_embedding_model(crate::embedding::model_id());
            for (uuid, content) in &bodies {
                match be.embed(content).and_then(|v| store_vector(&self.conn()?, WORDS, uuid, &v, be.name())) {
                    Ok(()) => made_bodies += 1,
                    Err(e) => { failed += 1; why.get_or_insert(e); }
                }
            }
        }
        let gists = self.ungisted_memories()?;
        if !gists.is_empty() {
            let be = backend()?;
            for (uuid, gist) in &gists {
                match be.embed(&crate::embedding::gist_text(gist)).and_then(|v| store_vector(&self.conn()?, GISTS, uuid, &v, be.name())) {
                    Ok(()) => made_gists += 1,
                    Err(e) => { failed += 1; why.get_or_insert(e); }
                }
            }
        }
        Ok((made_bodies, made_gists, failed, why))
    }

    /// Memories that have a body vector and a gist, but no gist vector yet, newest
    /// first. A vector of the wrong size counts as none (see [`VECTOR_BYTES`]).
    pub fn ungisted_memories(&self) -> Result<Vec<(String, String)>, String> {
        Ok(self.ungisted_in_order()?.into_iter().map(|(id, gist, _)| (id, gist)).collect())
    }

    /// The same, each with its time.
    fn ungisted_in_order(&self) -> Result<Vec<(String, String, String)>, String> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT s.memory_uuid, CAST(json_extract(s.payload, '$.gist') AS TEXT), s.created_at
               FROM memories s
               JOIN memory_embeddings e ON e.memory_uuid = s.memory_uuid AND {}
               LEFT JOIN memory_gist_embeddings g ON g.memory_uuid = s.memory_uuid
              WHERE NOT {} AND json_valid(s.payload)
                AND trim(COALESCE(json_extract(s.payload, '$.gist'), '')) <> ''
              ORDER BY s.rowid DESC",
            usable_sql("e.embedding"), usable_sql("g.embedding")
        )).map_err(|e| format!("Query failed: {}", e))?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, text_at(row, 1)?, row.get::<_, String>(2)?)))
            .map_err(|e| format!("Query failed: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn cache_gist_embedding(&self, uuid: &str, embedding: &[f32]) -> Result<(), String> {
        store_vector(&self.conn()?, GISTS, uuid, embedding, "")
    }

    /// Memories inside `window` holding any of `names` verbatim (case kept),
    /// with how many they hold. SQL narrows on ASCII names (case-blind, so it
    /// over-includes); the verbatim check is made here.
    fn name_hits(&self, names: &[String], window: &Window) -> Result<Vec<(MemoryEntry, usize)>, String> {
        let text = "(COALESCE(json_extract(payload, '$.gist'), '') || char(10) ||
                     COALESCE(json_extract(payload, '$.content'), ''))";
        let (wcond, wparams) = window.sql("created_at", 1);
        let mut params: Vec<String> = wparams;
        // Any name may match, so the narrowing is an OR — and only when every
        // name can narrow; one non-ASCII name means reading the window whole.
        let ncond = if names.iter().all(|n| n.is_ascii()) {
            let parts: Vec<String> = names.iter().map(|n| {
                params.push(format!("%{}%", escape_like(n)));
                format!("{text} LIKE ?{} ESCAPE '\\'", params.len())
            }).collect();
            format!("({})", parts.join(" OR "))
        } else {
            "1".to_string()
        };
        let gist = gist_sql("payload", 200);
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT memory_uuid,
                    {gist},
                    created_at, parent_uuid, {text}
               FROM memories WHERE json_valid(payload) AND {wcond} AND {ncond}
              ORDER BY created_at DESC"
        )).map_err(|e| format!("Query failed: {}", e))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))
            .map_err(|e| format!("Query failed: {}", e))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let body = text_at(row, 4).map_err(|e| e.to_string())?;
            let n = crate::dig::names_in(names, &body);
            if n == 0 { continue; }
            let uuid: String = row.get(0).map_err(|e| e.to_string())?;
            let parent: Option<String> = row.get(3).map_err(|e| e.to_string())?;
            let display_parent = parent.filter(|p| p != &uuid);
            out.push((MemoryEntry {
                memory_uuid: uuid,
                gist: text_at(row, 1).map_err(|e| e.to_string())?,
                created_at: row.get(2).map_err(|e| e.to_string())?,
                parent_uuid: display_parent, content: None, score: None,
                images: Vec::new(),
                images_unavailable: 0, replies: 0,
            }, n));
        }
        // All of them: the caller orders them by names held, then by meaning, and
        // only then cuts to the page. Cut here, before meaning is known, the
        // newest would stand in for the best.
        Ok(out)
    }

    /// Keyword search restricted to memories with no cached embedding — used
    /// by `semantic_search` to surface memories a backend outage left
    /// unembedded, so they degrade to keyword-findable rather than vanishing.
    fn keyword_search_unembedded(&self, query: &str, window: &Window, limit: usize, known: &Spelt) -> Result<Vec<MemoryEntry>, String> {
        self.holding_any(query, window, limit, known, true).map(|(entries, ..)| entries)
    }

    pub fn random(&self) -> Result<Option<MemoryEntry>, String> {
        self.random_in(&Window::all())
    }

    /// One memory at random from inside `window`.
    pub fn random_in(&self, window: &Window) -> Result<Option<MemoryEntry>, String> {
        let (cond, wparams) = window.sql("created_at", 1);
        let gist = gist_sql("payload", 200);
        let conn = self.conn()?;
        let result = conn.query_row(
            &format!("SELECT memory_uuid,
                    {gist},
                    created_at, parent_uuid
             FROM memories WHERE {cond} ORDER BY RANDOM() LIMIT 1"),
            rusqlite::params_from_iter(wparams.iter()), |row| {
                let uuid: String = row.get(0)?;
                let parent: Option<String> = row.get(3)?;
                let display_parent = parent.filter(|p| p != &uuid);
                Ok(MemoryEntry {
                    memory_uuid: uuid, gist: text_at(row, 1)?, created_at: row.get(2)?,
                    parent_uuid: display_parent, content: None, score: None,
                    images: Vec::new(),
                    images_unavailable: 0, replies: 0,
                })
            },
        ).optional().map_err(|e| format!("Query failed: {}", e))?;
        Ok(result)
    }

    /// The newest `limit` memories, newest first, each with its words, read through one
    /// connection: for a list that shows a few lines of each (a page of memories read
    /// with [`DatabaseManager::page`] and then [`DatabaseManager::get_full_content`]
    /// for each opens a connection for every memory). `before` leaves out what was kept
    /// after that time and `from` what was kept before it; a memory kept in either
    /// second is included. Words longer than `words` characters are cut there and end
    /// in an ellipsis.
    pub fn newest_with_words(
        &self, limit: usize, before: Option<&str>, from: Option<&str>, words: usize,
    ) -> Result<Vec<MemoryEntry>, String> {
        let gist = gist_sql("payload", 200);
        let content = content_sql("payload");
        let conn = self.conn()?;
        // One character more than is shown, so that a cut can be told from the whole.
        let mut stmt = conn.prepare(&format!(
            "SELECT CAST(memory_uuid AS TEXT), {gist} AS gist, COALESCE(CAST(created_at AS TEXT), ''),
                    CAST(parent_uuid AS TEXT), substr({content}, 1, ?2)
             FROM memories
             WHERE (?3 IS NULL OR created_at <= ?3) AND (?4 IS NULL OR created_at >= ?4)
             ORDER BY created_at DESC, rowid DESC LIMIT ?1"
        )).map_err(|e| format!("Query failed: {}", e))?;
        let rows = stmt.query_map(rusqlite::params![limit as i64, words.saturating_add(1) as i64, before, from], |row| {
            let uuid: String = row.get(0)?;
            let parent: Option<String> = row.get(3)?;
            let text = text_or_none(row, 4)?;
            Ok(MemoryEntry {
                parent_uuid: parent.filter(|p| p != &uuid),
                memory_uuid: uuid, gist: text_at(row, 1)?, created_at: row.get(2)?,
                content: text.map(|t| if t.chars().count() > words { t.chars().take(words).collect::<String>() + "…" } else { t }),
                score: None, images: Vec::new(), images_unavailable: 0, replies: 0,
            })
        }).map_err(|e| format!("Query failed: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn get_full_content(&self, uuid: &str) -> Result<Option<String>, String> {
        let conn = self.conn()?;
        conn.query_row(
            &format!("SELECT {} FROM memories WHERE memory_uuid = ?1", content_sql("payload")),
            rusqlite::params![uuid], |row| text_or_none(row, 0),
        ).optional().map(Option::flatten).map_err(|e| format!("Query failed: {}", e))
    }

    /// Give each of these its whole words, read through one connection: for a page of
    /// memories. ([`DatabaseManager::get_full_content`] for each opens the file for every
    /// memory, which was most of the wait when a folder was shown.) One that can't be
    /// read is left without.
    pub fn fill_words(&self, entries: &mut [MemoryEntry]) -> Result<(), String> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {} FROM memories WHERE memory_uuid = ?1", content_sql("payload")))
            .map_err(|e| format!("Query failed: {}", e))?;
        for e in entries {
            e.content = stmt.query_row([&e.memory_uuid], |row| text_or_none(row, 0)).ok().flatten();
        }
        Ok(())
    }

    /// What these results point onward to (search feature 4), read from the
    /// returned memories' gist and full content only.
    pub fn harvest(&self, entries: &[MemoryEntry], query: &str) -> crate::dig::Harvest {
        let texts: Vec<String> = entries.iter().map(|e| {
            let body = e.content.clone()
                .or_else(|| self.get_full_content(&e.memory_uuid).ok().flatten())
                .unwrap_or_default();
            format!("{}\n{}", e.gist, body)
        }).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let own: Vec<String> = entries.iter().map(|e| e.memory_uuid.clone()).collect();
        crate::dig::Harvest::of(&refs, query, &own).resolving(self)
    }

    /// How many memories lie inside `window` — the pool a windowed search drew from.
    pub fn count_in(&self, window: &Window) -> Result<usize, String> {
        let (cond, params) = window.sql("created_at", 1);
        let conn = self.conn()?;
        let c: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM memories WHERE {cond}"),
                rusqlite::params_from_iter(params.iter()), |r| r.get(0))
            .map_err(|e| format!("Count failed: {}", e))?;
        Ok(c as usize)
    }

    pub fn count(&self) -> Result<usize, String> {
        let conn = self.conn()?;
        let c: i64 = conn.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
            .map_err(|e| format!("Count failed: {}", e))?;
        Ok(c as usize)
    }

    /// Memories with no cached embedding. Non-zero means semantic search is
    /// answering from a partial index, so a caller presenting results as
    /// complete would be overstating them. Surfaced by `recall` in the CLI
    /// and MCP rather than left to stderr, which MCP callers never see.
    pub fn unembedded_count(&self) -> Result<usize, String> {
        let conn = self.conn()?;
        let c: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM memories m
             LEFT JOIN memory_embeddings e ON e.memory_uuid = m.memory_uuid
             WHERE NOT {}", usable_sql("e.embedding")),
            [],
            |r| r.get(0),
        ).map_err(|e| format!("Unembedded count failed: {}", e))?;
        Ok(c as usize)
    }

    /// This folder's own facts, read in one pass through a read-only connection: no
    /// schema is applied and nothing is written, so an older file is reported as it is.
    pub fn facts(&self) -> Result<Facts, String> {
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(&self.db_path, flags)
            .map_err(|e| format!("Couldn't open {}: {}", self.db_path, e))?;
        conn.busy_timeout(std::time::Duration::from_secs(30))
            .map_err(|e| format!("Couldn't open {}: {}", self.db_path, e))?;
        facts_of(&mut conn).map_err(|e| format!("Couldn't read {}: {}", self.db_path, e))
    }

    /// Count of memories created in the last `days` days.
    pub fn count_since_days(&self, days: u32) -> Result<usize, String> {
        let conn = self.conn()?;
        let modifier = format!("-{} days", days);
        let c: i64 = conn.query_row(
            "SELECT COUNT(*) FROM memories WHERE created_at >= datetime('now', ?1)",
            rusqlite::params![modifier],
            |r| r.get(0),
        ).map_err(|e| format!("Count-since-days failed: {}", e))?;
        Ok(c as usize)
    }

    /// Daily memory counts for the last `days` days, ordered oldest-first.
    /// Returns (date_iso, count) pairs for days that have activity. Days with
    /// zero memories are omitted; callers fill zeros as needed for charting.
    pub fn daily_activity(&self, days: u32) -> Result<Vec<(String, usize)>, String> {
        let conn = self.conn()?;
        let modifier = format!("-{} days", days);
        let mut stmt = conn.prepare(
            "SELECT date(created_at) as day, COUNT(*) as count
             FROM memories
             WHERE created_at >= datetime('now', ?1)
             GROUP BY day ORDER BY day ASC",
        ).map_err(|e| format!("Query failed: {}", e))?;
        let rows = stmt.query_map(rusqlite::params![modifier], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
        }).map_err(|e| format!("Query failed: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// How many memories were kept on each day since `since` (a stored time), by this
    /// computer's own days: [`DatabaseManager::daily_activity`] counts by UTC's.
    pub fn kept_by_local_day(&self, since: &str) -> Result<Vec<(String, i64)>, String> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT date(created_at, 'localtime') AS day, COUNT(*) FROM memories
             WHERE created_at >= ?1 AND day IS NOT NULL GROUP BY day ORDER BY day",
        ).map_err(|e| format!("Query failed: {}", e))?;
        let rows = stmt.query_map([since], |row| Ok((row.get(0)?, row.get(1)?))).map_err(|e| format!("Query failed: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// How many memories were kept after `since` (a stored time).
    pub fn kept_after(&self, since: &str) -> Result<i64, String> {
        let conn = self.conn()?;
        conn.query_row("SELECT COUNT(*) FROM memories WHERE created_at > ?1", [since], |row| row.get(0))
            .map_err(|e| format!("Query failed: {}", e))
    }

    /// Timestamp of the most recent memory (ISO 8601 UTC), or None if empty.
    /// Used for "last write Xm ago" displays.
    pub fn last_write_timestamp(&self) -> Result<Option<String>, String> {
        let conn = self.conn()?;
        conn.query_row(
            "SELECT MAX(created_at) FROM memories",
            [],
            |row| row.get::<_, Option<String>>(0),
        ).map_err(|e| format!("Query failed: {}", e))
    }

    /// All memories in the same thread as `uuid`, ordered oldest-first.
    /// A thread is the recursive ancestor chain plus all descendants —
    /// every memory sharing the same root via parent_uuid.
    pub fn thread_for(&self, uuid: &str, limit: usize) -> Result<Vec<MemoryEntry>, String> {
        let resolved = self.resolve_uuid(uuid)?
            .ok_or_else(|| format!("Memory not found: {}", uuid))?;
        let (gist, content) = (gist_sql("m.payload", 200), content_sql("m.payload"));
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "WITH target AS (
                SELECT root_uuid FROM memory_chains WHERE memory_uuid = ?1 LIMIT 1
             )
             SELECT m.memory_uuid,
                    {gist} as gist,
                    m.created_at,
                    m.parent_uuid,
                    {content} as content
             FROM memories m
             JOIN memory_chains c ON c.memory_uuid = m.memory_uuid
             WHERE c.root_uuid = (SELECT root_uuid FROM target)
             ORDER BY m.created_at ASC
             LIMIT ?2",
        )).map_err(|e| format!("Query failed: {}", e))?;
        let rows = stmt.query_map(rusqlite::params![resolved, limit], |row| {
            Ok(MemoryEntry {
                memory_uuid: row.get(0)?,
                gist: text_at(row, 1)?,
                created_at: row.get(2)?,
                parent_uuid: row.get(3)?,
                content: text_or_none(row, 4)?,
                score: None,
                images: Vec::new(),
                images_unavailable: 0, replies: 0,
            })
        }).map_err(|e| format!("Query failed: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// The whole thread `id` (a UUID or prefix) belongs to: up from `id` to its root, then every memory under
    /// that root, oldest first, inside `window`, at most `limit` of them
    /// (search feature 6).
    ///
    /// The walk is written out rather than read from `memory_chains`, whose
    /// anchor misses a memory whose parent is not in this store: here a
    /// self-parented root, a NULL parent and a parent that is not here all
    /// end the upward walk at the last memory reached. `UNION` (not `UNION
    /// ALL`) keeps a malformed cycle from walking forever.
    pub fn thread_in(&self, id: &str, window: &Window, limit: usize) -> Result<Thread, String> {
        let root = self.thread_root(id)?;
        let conn = self.conn()?;
        let down = THREAD_DOWN;

        // Counted apart from the page, so the scope line can say how much of
        // a long thread the page shows.
        let (ccond, cparams) = window.sql("m.created_at", 2);
        let mut count_params: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(root.clone())];
        count_params.extend(cparams.into_iter().map(|p| Box::new(p) as Box<dyn rusqlite::types::ToSql>));
        let total: i64 = conn.query_row(
            &format!("{down} SELECT COUNT(*) FROM memories m JOIN down ON m.memory_uuid = down.uuid
                      WHERE {ccond}"),
            rusqlite::params_from_iter(count_params.iter()), |r| r.get(0),
        ).map_err(|e| format!("Thread walk failed: {}", e))?;

        let (wcond, wparams) = window.sql("m.created_at", 3);
        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> =
            vec![Box::new(root.clone()), Box::new(limit as i64)];
        params.extend(wparams.into_iter().map(|p| Box::new(p) as Box<dyn rusqlite::types::ToSql>));

        let gist = gist_sql("m.payload", 200);
        let mut stmt = conn.prepare(&format!(
            "{down} SELECT m.memory_uuid,
                    {gist},
                    m.created_at, m.parent_uuid
               FROM memories m JOIN down ON m.memory_uuid = down.uuid
              WHERE {wcond}
              ORDER BY m.created_at ASC, m.rowid ASC LIMIT ?2"
        )).map_err(|e| format!("Query failed: {}", e))?;
        let entries = stmt.query_map(rusqlite::params_from_iter(params.iter()), |row| {
            let uuid: String = row.get(0)?;
            let parent: Option<String> = row.get(3)?;
            let display_parent = parent.filter(|p| p != &uuid);
            Ok(MemoryEntry {
                memory_uuid: uuid, gist: text_at(row, 1)?, created_at: row.get(2)?,
                parent_uuid: display_parent, content: None, score: None,
                images: Vec::new(),
                images_unavailable: 0, replies: 0,
            })
        }).map_err(|e| format!("Query failed: {}", e))?
            .collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;

        Ok(Thread { root, total: total as usize, entries })
    }

    /// Lines matching every term of `terms` (search feature 2), newest memory
    /// first, inside `window` and — when `thread` names one — inside that
    /// thread. Reads gist and FULL content; at most `limit` lines are kept,
    /// all are counted.
    pub fn grep_in(
        &self, terms: &crate::dig::Terms, window: &Window, thread: Option<&str>, limit: usize,
    ) -> Result<crate::dig::Dig, String> {
        let text = "(COALESCE(json_extract(m.payload, '$.gist'), '') || char(10) ||
                     COALESCE(json_extract(m.payload, '$.content'), ''))";
        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        let (head, join) = match thread {
            Some(id) => {
                params.push(Box::new(self.thread_root(id)?));
                (THREAD_DOWN, "JOIN down ON m.memory_uuid = down.uuid")
            }
            None => ("", ""),
        };
        let (wcond, wparams) = window.sql("m.created_at", params.len() + 1);
        params.extend(wparams.into_iter().map(|p| Box::new(p) as Box<dyn rusqlite::types::ToSql>));
        let (gcond, gparams) = terms.sql(text, params.len() + 1);
        params.extend(gparams.into_iter().map(|p| Box::new(p) as Box<dyn rusqlite::types::ToSql>));

        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "{head} SELECT m.memory_uuid, m.created_at,
                    CAST(json_extract(m.payload, '$.gist') AS TEXT), CAST(json_extract(m.payload, '$.content') AS TEXT)
               FROM memories m {join}
              WHERE json_valid(m.payload) AND {wcond} AND {gcond}
              ORDER BY m.created_at DESC, m.rowid DESC"
        )).map_err(|e| format!("Query failed: {}", e))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))
            .map_err(|e| format!("Query failed: {}", e))?;
        let mut dig = crate::dig::Dig::default();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let uuid: String = row.get(0).map_err(|e| e.to_string())?;
            let created_at: String = row.get(1).map_err(|e| e.to_string())?;
            let gist = text_or_none(row, 2).map_err(|e| e.to_string())?;
            let content = text_or_none(row, 3).map_err(|e| e.to_string())?;
            let body = match (gist, content) {
                (Some(g), Some(c)) => format!("{g}\n{c}"),
                (g, c) => g.or(c).unwrap_or_default(),
            };
            dig.take(terms, &uuid, &created_at, None, &body, limit);
        }
        Ok(dig)
    }

    /// The root of the thread `id` belongs to: the walk up `parent_uuid`
    /// ends at a self-parented root, a NULL parent, or a parent not here.
    fn thread_root(&self, id: &str) -> Result<String, String> {
        let target = self.resolve_uuid(id)?
            .ok_or_else(|| format!("No memory matches {}", id))?;
        let conn = self.conn()?;
        conn.query_row(
            "WITH RECURSIVE up(uuid, parent, depth) AS (
                SELECT memory_uuid, parent_uuid, 0 FROM memories WHERE memory_uuid = ?1
                UNION
                SELECT m.memory_uuid, m.parent_uuid, up.depth + 1
                  FROM memories m JOIN up ON m.memory_uuid = up.parent
                 WHERE up.parent IS NOT up.uuid AND up.depth < 100000
             )
             SELECT uuid FROM up ORDER BY depth DESC LIMIT 1",
            rusqlite::params![&target], |r| r.get(0),
        ).optional().map_err(|e| format!("Thread walk failed: {}", e))?
            .ok_or_else(|| format!("No memory matches {}", id))
    }

    /// Currently-configured embedding model name, or None if not set.
    pub fn get_embedding_model(&self) -> Result<Option<String>, String> {
        let conn = self.conn()?;
        let opt: Option<String> = conn.query_row(
            "SELECT value FROM embedding_meta WHERE key = 'model'",
            [],
            |row| row.get(0),
        ).optional().map_err(|e| format!("Query failed: {}", e))?;
        Ok(opt)
    }

    /// Resolve a short UUID prefix to its full UUID. Errors on ambiguity
    /// instead of silently picking whichever row SQLite returns first — a
    /// wrong pick here threads a write onto the wrong lineage, which cannot
    /// be undone in an append-only log. An empty prefix names no memory, and `%`
    /// and `_` are characters to match, never LIKE wildcards.
    fn resolve_uuid(&self, partial: &str) -> Result<Option<String>, String> {
        if partial.is_empty() { return Ok(None); }
        if partial.len() == 36 { return Ok(Some(partial.to_uppercase())); }
        let conn = self.conn()?;
        let pattern = format!("{}%", escape_like(&partial.to_uppercase()));
        let mut stmt = conn.prepare(
            "SELECT memory_uuid FROM memories WHERE memory_uuid LIKE ?1 ESCAPE '\\' LIMIT 5"
        ).map_err(|e| format!("UUID resolve failed: {}", e))?;
        let matches: Vec<String> = stmt.query_map(rusqlite::params![&pattern], |row| row.get(0))
            .map_err(|e| format!("UUID resolve failed: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("UUID resolve failed: {}", e))?;

        match matches.len() {
            0 => Ok(None),
            1 => Ok(Some(matches.into_iter().next().unwrap())),
            _ => {
                let total: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM memories WHERE memory_uuid LIKE ?1 ESCAPE '\\'",
                    rusqlite::params![&pattern],
                    |r| r.get(0),
                ).map_err(|e| format!("UUID resolve failed: {}", e))?;
                // Each in full: two can share all eight characters every listing
                // shows, and then only the whole ID tells them apart.
                let shown = matches;
                Err(format!(
                    "{} '{}' matches {} memories ({}{}). The whole ID picks out one",
                    AMBIGUOUS_PREFIX, partial, total, shown.join(", "),
                    if total as usize > shown.len() { ", ..." } else { "" }
                ))
            }
        }
    }

    // =========================================================================
    // EMBEDDING CACHE
    // =========================================================================

    pub fn cache_embedding(&self, uuid: &str, embedding: &[f32]) -> Result<(), String> {
        store_vector(&self.conn()?, WORDS, uuid, embedding, "")
    }

    pub fn get_cached_embeddings(&self) -> Result<Vec<crate::embedding::CachedEmbedding>, String> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT e.memory_uuid,
                    COALESCE(CASE WHEN json_valid(s.payload) THEN CAST(COALESCE(json_extract(s.payload, '$.gist'),
                             substr(json_extract(s.payload, '$.content'), 1, 120)) AS TEXT) END,
                             substr(s.payload, 1, 120), ''),
                    s.created_at, e.embedding,
                    length(CAST(trim({}, ' ' || char(9, 10, 13)) AS BLOB))
             FROM memory_embeddings e
             JOIN memories s ON s.memory_uuid = e.memory_uuid", embedded_sql("s.payload")
        )).map_err(|e| format!("Query failed: {}", e))?;

        let rows = stmt.query_map([], |row| {
            // Read as whatever it is: a vector stored as text is passed over as one of
            // the wrong size is, where an error would end the search of the whole folder.
            let blob = match row.get_ref(3)? {
                rusqlite::types::ValueRef::Blob(b) => b,
                _ => return Ok(None),
            };
            let uuid: String = row.get(0)?;
            match crate::embedding::blob_to_embedding(blob) {
                Ok(embedding) => Ok(Some(crate::embedding::CachedEmbedding {
                    memory_uuid: uuid, gist: text_at(row, 1)?,
                    created_at: row.get(2)?, embedding,
                    bytes: row.get::<_, i64>(4)?.max(0) as usize,
                })),
                Err(e) => {
                    eprintln!("[geniuz] Skipping corrupted embedding for {}: {}", uuid.chars().take(8).collect::<String>(), e);
                    Ok(None)
                }
            }
        }).map_err(|e| format!("Query failed: {}", e))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map(|v| v.into_iter().flatten().collect())
            .map_err(|e| e.to_string())
    }

    pub fn unembedded_memories(&self) -> Result<Vec<(String, String)>, String> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT s.memory_uuid, {}
             FROM memories s
             LEFT JOIN memory_embeddings e ON e.memory_uuid = s.memory_uuid
             WHERE NOT {} ORDER BY s.rowid DESC", embedded_sql("s.payload"), usable_sql("e.embedding")
        )).map_err(|e| format!("Query failed: {}", e))?;

        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, text_at(row, 1)?))
        }).map_err(|e| format!("Query failed: {}", e))?;

        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn embedding_count(&self) -> Result<usize, String> {
        let conn = self.conn()?;
        let c: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM memory_embeddings WHERE {}", usable_sql("embedding")), [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        Ok(c as usize)
    }

    pub fn set_embedding_model(&self, model: &str) -> Result<(), String> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO embedding_meta (key, value) VALUES ('model', ?1)",
            rusqlite::params![model],
        ).map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Result of a successful write. `embedded` is false when both embedding
/// backends were unavailable — the memory is still saved and keyword
/// searchable, but callers (CLI, MCP) can now tell the difference instead
/// of getting a uniform "success" regardless of embedding state.
/// Every memory under the root bound to `?1`, the root included.
const THREAD_DOWN: &str = "WITH RECURSIVE down(uuid) AS (
        SELECT ?1
        UNION
        SELECT m.memory_uuid FROM memories m JOIN down ON m.parent_uuid = down.uuid
         WHERE m.memory_uuid IS NOT m.parent_uuid
     )";

/// A whole thread, as [`DatabaseManager::thread_in`] reads it.
pub struct Thread {
    /// The root the walk reached.
    pub root: String,
    /// Memories in the thread inside the window — may exceed `entries.len()`.
    pub total: usize,
    /// Oldest first, at most the limit asked for.
    pub entries: Vec<MemoryEntry>,
}

/// A folder's own facts, as [`DatabaseManager::facts`] reads them. A number that
/// needs a table an older file doesn't have is `None`: not known, rather than 0.
///
/// Threads: a root is a memory with no parent, or one stored as its own parent (how
/// a thread's first memory is kept); every other memory is a reply. Each memory is
/// counted once, as a root with replies (`started`), a reply, or a root with none
/// (`alone`), so `started + replies + alone == memories`. `parent_missing` counts
/// the replies whose parent is not in this folder; they are among `replies` too.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub memories: usize,
    pub started: usize,
    pub replies: usize,
    pub alone: usize,
    pub parent_missing: usize,
    /// Memories with a vector for their words that search by meaning can use.
    pub by_meaning: Option<usize>,
    /// Memories with a vector for their gist.
    pub gists: Option<usize>,
    /// Images that can be shown (not withdrawn), and their stored size.
    pub images: Option<usize>,
    pub image_bytes: Option<u64>,
    /// Images the folder's owner took back: the row is kept, the bytes are not.
    pub images_withdrawn: Option<usize>,
    /// When the first and the last memory were kept, as stored (UTC).
    pub first_written: Option<String>,
    pub last_written: Option<String>,
}

/// Whether the file has this table. Older files lack the newer ones, and a read must
/// not create them.
fn has_table(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    // In either case, as SQLite itself takes a table's name.
    conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 COLLATE NOCASE", [name], |_| Ok(()))
        .optional()
        .map(|found| found.is_some())
}

/// Images that can be shown, their stored bytes, and how many were withdrawn; `None`
/// for a file from before images.
pub fn image_totals(conn: &Connection) -> rusqlite::Result<Option<(usize, u64, usize)>> {
    if !has_table(conn, "images")? {
        return Ok(None);
    }
    conn.query_row(
        "SELECT COALESCE(SUM(withdrawn_at IS NULL), 0), COALESCE(SUM(length(data)), 0),
                COALESCE(SUM(withdrawn_at IS NOT NULL), 0) FROM images",
        [],
        |r| Ok(Some((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as usize))),
    )
}

/// The facts of the folder open on `conn`, inside one read transaction so the
/// numbers come from the same moment. Only reads.
pub fn facts_of(conn: &mut Connection) -> rusqlite::Result<Facts> {
    let tx = conn.transaction()?;
    let mut f = tx.query_row(
        "SELECT COUNT(*),
                COALESCE(SUM(root AND has_reply), 0),
                COALESCE(SUM(NOT root), 0),
                COALESCE(SUM(root AND NOT has_reply), 0),
                COALESCE(SUM(NOT root AND NOT parent_here), 0),
                MIN(created_at), MAX(created_at)
         FROM (SELECT m.created_at,
                      (m.parent_uuid IS NULL OR m.parent_uuid = m.memory_uuid) AS root,
                      EXISTS(SELECT 1 FROM memories c WHERE c.parent_uuid = m.memory_uuid
                             AND c.memory_uuid <> m.memory_uuid) AS has_reply,
                      EXISTS(SELECT 1 FROM memories p WHERE p.memory_uuid = m.parent_uuid) AS parent_here
               FROM memories m)",
        [],
        |r| {
            let n = |i| r.get::<_, i64>(i).map(|v| v as usize);
            Ok(Facts {
                memories: n(0)?, started: n(1)?, replies: n(2)?, alone: n(3)?, parent_missing: n(4)?,
                first_written: r.get(5)?, last_written: r.get(6)?,
                ..Facts::default()
            })
        },
    )?;
    // Vectors are counted for memories that are here, and only those search can use.
    let vectors = |table: &str| -> rusqlite::Result<Option<usize>> {
        if !has_table(&tx, table)? {
            return Ok(None);
        }
        tx.query_row(
            &format!("SELECT COUNT(*) FROM memories m JOIN {table} e ON e.memory_uuid = m.memory_uuid
                      WHERE {}", usable_sql("e.embedding")),
            [],
            |r| r.get::<_, i64>(0).map(|v| Some(v as usize)),
        )
    };
    f.by_meaning = vectors("memory_embeddings")?;
    f.gists = vectors("memory_gist_embeddings")?;
    if let Some((count, bytes, withdrawn)) = image_totals(&tx)? {
        (f.images, f.image_bytes, f.images_withdrawn) = (Some(count), Some(bytes), Some(withdrawn));
    }
    Ok(f)
}

#[derive(Debug)]
pub struct KeepResult {
    pub uuid: String,
    /// The whole ID, of which `uuid` is the first eight characters.
    pub memory_uuid: String,
    pub embedded: bool,
    /// Short IDs of the images kept with it, in order. Empty for most memories.
    pub images: Vec<String>,
    /// What the search model said when it loaded and didn't embed this memory (a model
    /// of another size, say): a backfill fails the same way until that changes. None
    /// when it was embedded, or when no model could be loaded.
    pub why_not_embedded: Option<String>,
    /// True when it has no vectors only because the search model isn't on this computer
    /// yet: it gets them once the model is here, without anyone asking.
    pub waiting_for_model: bool,
}

/// An image to keep with a memory.
#[derive(Debug, Clone)]
pub enum Attach {
    /// New bytes, prepared by `pictures::prepare`.
    New(crate::pictures::Picture),
    /// One this folder already holds, by its ID (8 characters or more) or FOLDER:IMAGE address.
    Existing(String),
}

/// An image without its bytes.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ImageInfo {
    pub image_uuid: String,
    pub media_type: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// What a Claude model spends to look at it.
    pub tokens: u32,
    pub created_at: String,
    /// How many memories show it.
    pub used_by: u32,
    /// True once the folder's owner has taken it back: its bytes and size are gone.
    pub unavailable: bool,
    /// When that was. Kept in the file for the owner, and told to no reader.
    #[serde(skip_serializing)]
    pub withdrawn_at: Option<String>,
    /// When the folder's owner last put another image in its place, if they did.
    pub replaced_at: Option<String>,
}

/// What `geniuz image admin` asks before it acts, and reports after.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ImageChange {
    pub image: ImageInfo,
    /// Short IDs of the memories that show it, oldest first.
    pub memories: Vec<String>,
    /// Whether every copy of the old bytes is out of the file and its write-ahead log.
    pub erased: bool,
}

const IMAGE_INFO_COLUMNS: &str = "image_uuid, media_type, width, height, bytes, tokens, created_at, used_by, withdrawn_at, replaced_at";

fn image_info_row(r: &rusqlite::Row) -> rusqlite::Result<ImageInfo> {
    Ok(ImageInfo {
        image_uuid: r.get(0)?, media_type: r.get(1)?, width: r.get(2)?, height: r.get(3)?,
        bytes: r.get(4)?, tokens: r.get(5)?, created_at: r.get(6)?, used_by: r.get(7)?,
        withdrawn_at: r.get(8)?, replaced_at: r.get(9)?,
        unavailable: r.get::<_, Option<String>>(8)?.is_some(),
    })
}

impl MemoryEntry {
    /// What a list line says about a memory's images: nothing for most, else
    /// ` · image 1B2C3D4E` or ` · 2 images: 1B2C3D4E 5F6A7B8C`. The ID is what
    /// `geniuz image <ID>` and the MCP recall take to show it.
    pub fn image_mark(&self) -> String {
        match self.images.len() {
            0 => String::new(),
            1 => format!(" · image {}", self.images[0]),
            n => format!(" · {} images: {}", n, self.images.join(" ")),
        }
    }

    /// The same, for where one memory is opened and read: it also says, in a few
    /// words and nothing more, when an image it showed is unavailable.
    pub fn image_mark_opened(&self) -> String {
        format!("{}{}", self.image_mark(), self.unavailable_note())
    }

    /// " · 2 replies", or nothing.
    pub fn reply_mark(&self) -> String {
        if self.replies == 0 { String::new() } else { format!(" · {}", crate::dig::count(self.replies, "reply", "replies")) }
    }

    /// " · 1 image unavailable", or nothing.
    pub fn unavailable_note(&self) -> String {
        match self.images_unavailable {
            0 => String::new(),
            1 => " · 1 image unavailable".to_string(),
            n => format!(" · {} images unavailable", n),
        }
    }
}

impl DatabaseManager {
    /// An image's full ID from its first characters or its FOLDER:IMAGE address.
    /// None when this folder has no such image; an error when several match.
    pub fn resolve_image(&self, partial: &str) -> Result<Option<String>, String> {
        let partial = partial.trim();
        // An address naming another folder is not an image here, as with memories.
        if let Some((folder, _)) = partial.rsplit_once(':') {
            let here: Option<String> = self.conn()?
                .query_row("SELECT value FROM _meta WHERE key = 'folder_uuid'", [], |r| r.get(0))
                .ok();
            if here.is_some_and(|h| !h.to_uppercase().starts_with(&folder.trim().to_uppercase())) {
                return Ok(None);
            }
        }
        let partial = partial.rsplit_once(':').map(|(_, i)| i).unwrap_or(partial).trim().to_uppercase();
        if partial.len() < 8 || partial.len() > 36 || !partial.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            return Ok(None);
        }
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT image_uuid FROM images WHERE substr(image_uuid, 1, 8) = ?1 AND image_uuid LIKE ?2 LIMIT 5")
            .map_err(|e| format!("Image lookup failed: {}", e))?;
        let found: Vec<String> = stmt
            .query_map(rusqlite::params![&partial[..8], format!("{}%", partial)], |r| r.get(0))
            .map_err(|e| format!("Image lookup failed: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Image lookup failed: {}", e))?;
        match found.len() {
            0 => Ok(None),
            1 => Ok(found.into_iter().next()),
            _ => Err(format!("More than one image starts with {}. Use more of its ID.", partial)),
        }
    }

    /// Fill in `images` for these memories: one query for the lot. A folder
    /// with no image tables (opened read-only by an older file) leaves them empty.
    pub fn mark_images(&self, entries: &mut [MemoryEntry]) {
        for some in entries.chunks_mut(AT_ONCE) {
            self.mark_images_of(some);
        }
    }

    fn mark_images_of(&self, entries: &mut [MemoryEntry]) {
        // A file with no image tables has no images: quiet. Anything else that goes
        // wrong is said, so attachments are never hidden without a word.
        let complain = |what: &dyn std::fmt::Display| {
            let what = what.to_string();
            if !what.contains("no such table") {
                eprintln!("[geniuz] Couldn't read which memories have images: {}", what);
            }
        };
        let conn = match self.conn() { Ok(c) => c, Err(e) => return complain(&e) };
        let marks = vec!["?"; entries.len()].join(",");
        let mut stmt = match conn.prepare(&format!(
            "SELECT mi.memory_uuid, substr(mi.image_uuid, 1, 8), i.withdrawn_at IS NOT NULL \
             FROM memory_images mi JOIN images i ON i.image_uuid = mi.image_uuid \
             WHERE mi.memory_uuid IN ({marks}) ORDER BY mi.position"
        )) { Ok(s) => s, Err(e) => return complain(&e) };
        let ids: Vec<&str> = entries.iter().map(|e| e.memory_uuid.as_str()).collect();
        let rows = match stmt.query_map(rusqlite::params_from_iter(ids), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?))) {
            Ok(r) => r, Err(e) => return complain(&e),
        };
        // A withdrawn image is counted and not named: a list line says nothing of it.
        let mut by: std::collections::HashMap<String, (Vec<String>, u32)> = std::collections::HashMap::new();
        for (m, i, gone) in rows.flatten() {
            let slot = by.entry(m).or_default();
            if gone { slot.1 += 1 } else { slot.0.push(i) }
        }
        for e in entries.iter_mut() {
            (e.images, e.images_unavailable) = by.remove(&e.memory_uuid).unwrap_or_default();
        }
    }

    /// Fill in `replies` for these memories.
    pub fn mark_replies(&self, entries: &mut [MemoryEntry]) {
        let by = self.reply_counts(entries.iter().map(|e| e.memory_uuid.as_str()));
        for e in entries.iter_mut() {
            e.replies = by.get(&e.memory_uuid).copied().unwrap_or(0);
        }
    }

    /// How many memories answer each of these directly, by full ID; one with none is left
    /// out. Where it can't be read, that is said and nothing is counted.
    pub fn reply_counts<'a>(&self, ids: impl Iterator<Item = &'a str>) -> std::collections::HashMap<String, usize> {
        let mut ids: Vec<&str> = ids.collect();
        ids.sort_unstable();
        ids.dedup();
        let mut by = std::collections::HashMap::new();
        for some in ids.chunks(AT_ONCE) {
            let read = || -> Result<Vec<(String, usize)>, String> {
                let conn = self.conn()?;
                let marks = vec!["?"; some.len()].join(",");
                // (A root can be stored as its own parent; that is no reply.)
                let mut stmt = conn.prepare(&format!(
                    "SELECT parent_uuid, COUNT(*) FROM memories \
                     WHERE parent_uuid IN ({marks}) AND memory_uuid <> parent_uuid GROUP BY parent_uuid"
                )).map_err(|e| e.to_string())?;
                let rows = stmt.query_map(rusqlite::params_from_iter(some), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize)))
                    .map_err(|e| e.to_string())?;
                Ok(rows.flatten().collect())
            };
            match read() {
                Ok(some) => by.extend(some),
                Err(e) => { eprintln!("[geniuz] Couldn't read which memories have replies: {}", e); break; }
            }
        }
        by
    }

    /// The newest memory that answers this one directly, by its full ID. It may have been
    /// answered in turn, and says so.
    pub fn newest_reply(&self, memory_uuid: &str) -> Result<Option<MemoryEntry>, String> {
        let gist = gist_sql("payload", 200);
        let found = self.conn()?.query_row(
            &format!("SELECT CAST(memory_uuid AS TEXT), {gist}, COALESCE(CAST(created_at AS TEXT), '') FROM memories
                       WHERE parent_uuid = ?1 AND memory_uuid <> ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1"),
            [memory_uuid],
            |row| Ok(MemoryEntry {
                memory_uuid: row.get(0)?, gist: text_at(row, 1)?, created_at: row.get(2)?,
                parent_uuid: Some(memory_uuid.to_string()), content: None, score: None,
                images: Vec::new(), images_unavailable: 0, replies: 0,
            }),
        ).optional().map_err(|e| format!("Query failed: {}", e))?;
        Ok(found.map(|r| {
            let mut one = [r];
            self.mark_replies(&mut one);
            let [r] = one;
            r
        }))
    }

    /// Where a thread went on below the direct replies: how many memories answer an answer to
    /// this one, at any depth, and the last kept of them. None where the last word is a
    /// direct reply, which [`Self::newest_reply`] names, or where there is nothing further.
    pub fn further_on(&self, memory_uuid: &str) -> Result<Option<(usize, MemoryEntry)>, String> {
        let gist = gist_sql("m.payload", 200);
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "{THREAD_DOWN} SELECT CAST(m.memory_uuid AS TEXT), {gist}, COALESCE(CAST(m.created_at AS TEXT), ''), m.parent_uuid,
                    COUNT(*) OVER (), SUM(m.parent_uuid IS ?1) OVER ()
               FROM memories m JOIN down ON m.memory_uuid = down.uuid
              WHERE m.memory_uuid <> ?1 ORDER BY m.created_at DESC, m.rowid DESC LIMIT 1"
        )).map_err(|e| e.to_string())?;
        let last = stmt.query_row([memory_uuid], |row| {
            let parent: Option<String> = row.get(3)?;
            Ok((row.get::<_, i64>(4)? - row.get::<_, i64>(5)?, MemoryEntry {
                memory_uuid: row.get(0)?, gist: text_at(row, 1)?, created_at: row.get(2)?,
                parent_uuid: parent, content: None, score: None, images: Vec::new(), images_unavailable: 0, replies: 0,
            }))
        }).optional().map_err(|e| format!("Query failed: {}", e))?;
        Ok(last.filter(|(n, e)| *n > 0 && e.parent_uuid.as_deref() != Some(memory_uuid)).map(|(n, e)| (n as usize, e)))
    }

    /// The images a memory shows, in order, without their bytes.
    pub fn images_of(&self, memory: &str) -> Result<Vec<ImageInfo>, String> {
        let Some(full) = self.resolve_uuid(memory)? else { return Ok(Vec::new()) };
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {IMAGE_INFO_COLUMNS} FROM image_info WHERE image_uuid IN \
                 (SELECT image_uuid FROM memory_images WHERE memory_uuid = ?1) \
                 ORDER BY (SELECT position FROM memory_images mi WHERE mi.memory_uuid = ?1 AND mi.image_uuid = image_info.image_uuid)"
            ))
            .map_err(|e| format!("Failed to read images: {}", e))?;
        let rows = stmt
            .query_map([&full], image_info_row)
            .map_err(|e| format!("Failed to read images: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read images: {}", e))?;
        Ok(rows)
    }

    /// Every image kept in this folder, newest first, without their bytes. One
    /// that was withdrawn is not listed.
    pub fn images(&self) -> Result<Vec<ImageInfo>, String> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(&format!("SELECT {IMAGE_INFO_COLUMNS} FROM image_info WHERE withdrawn_at IS NULL ORDER BY created_at DESC, image_uuid"))
            .map_err(|e| format!("Failed to read images: {}", e))?;
        let rows = stmt
            .query_map([], image_info_row)
            .map_err(|e| format!("Failed to read images: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read images: {}", e))?;
        Ok(rows)
    }

    /// One image with its bytes.
    pub fn image(&self, id: &str) -> Result<Option<(ImageInfo, Vec<u8>)>, String> {
        let Some(full) = self.resolve_image(id)? else { return Ok(None) };
        let conn = self.conn()?;
        let info = conn
            .query_row(&format!("SELECT {IMAGE_INFO_COLUMNS} FROM image_info WHERE image_uuid = ?1"), [&full], image_info_row)
            .map_err(|e| format!("Failed to read image: {}", e))?;
        // A withdrawn image has no bytes: the caller reads `withdrawn_at` and says so.
        let data: Option<Vec<u8>> = conn
            .query_row("SELECT data FROM images WHERE image_uuid = ?1", [&full], |r| r.get(0))
            .map_err(|e| format!("Failed to read image: {}", e))?;
        Ok(Some((info, data.unwrap_or_default())))
    }

    /// Take an image back: erase its bytes, hash and size and keep the row, so a
    /// memory that showed it can say an image is unavailable. At the owner's word.
    pub fn withdraw_image(&self, id: &str) -> Result<ImageChange, String> {
        self.change_image(id, None)
    }

    /// Put another image in an image's place, for every memory that shows it.
    /// For the folder's owner only.
    pub fn replace_image(&self, id: &str, with: &crate::pictures::Picture) -> Result<ImageChange, String> {
        self.change_image(id, Some(with))
    }

    fn change_image(&self, id: &str, with: Option<&crate::pictures::Picture>) -> Result<ImageChange, String> {
        let full = self.resolve_image(id)?
            .ok_or_else(|| format!("No image {} in this folder.", id.trim().to_uppercase()))?;
        let conn = self.conn()?;
        let was = conn
            .query_row(&format!("SELECT {IMAGE_INFO_COLUMNS} FROM image_info WHERE image_uuid = ?1"), [&full], image_info_row)
            .map_err(|e| format!("Failed to read image: {}", e))?;
        if was.withdrawn_at.is_some() {
            return Err(format!(
                "Image {} is already unavailable, and stays that way: keep a new image in a reply instead.",
                &full[..8]
            ));
        }
        if let Some(p) = with {
            let other: Option<String> = conn
                .query_row("SELECT image_uuid FROM images WHERE sha256 = ?1", [&p.sha256], |r| r.get(0))
                .optional()
                .map_err(|e| format!("Failed to look up image: {}", e))?;
            match other {
                Some(o) if o == full => return Err("That is the same image: nothing to replace.".to_string()),
                Some(o) => return Err(format!(
                    "That image is already in this folder as {}. An image is stored once; withdraw this one instead.",
                    o.chars().take(8).collect::<String>()
                )),
                None => {}
            }
        }
        // Freed pages are overwritten with zeros, not left for a later write to
        // cover: this is what makes the old bytes unrecoverable from the file.
        conn.execute_batch("PRAGMA secure_delete = ON;")
            .map_err(|e| format!("Couldn't prepare to erase: {}", e))?;
        let tx = conn.unchecked_transaction().map_err(|e| format!("Failed to begin transaction: {}", e))?;
        // The trigger lets one named image through, for this transaction only.
        tx.execute("INSERT OR REPLACE INTO _meta (key, value) VALUES ('image_change_allowed', ?1)", [&full])
            .map_err(|e| format!("Couldn't change the image: {}", e))?;
        match with {
            None => tx.execute(
                &format!("UPDATE images SET data = NULL, sha256 = NULL, width = 0, height = 0, withdrawn_at = {NOW_UTC} WHERE image_uuid = ?1"),
                [&full],
            ),
            Some(p) => tx.execute(
                &format!("UPDATE images SET data = ?2, sha256 = ?3, width = ?4, height = ?5, media_type = ?6, replaced_at = {NOW_UTC} WHERE image_uuid = ?1"),
                rusqlite::params![&full, &p.data, &p.sha256, p.width, p.height, crate::pictures::MEDIA_TYPE],
            ),
        }
        .map_err(|e| format!("Couldn't change the image: {}", e))?;
        tx.execute("DELETE FROM _meta WHERE key = 'image_change_allowed'", [])
            .map_err(|e| format!("Couldn't change the image: {}", e))?;
        tx.commit().map_err(|e| format!("Failed to commit: {}", e))?;
        // The image is withdrawn or replaced by now, whatever happens here: a copy that
        // couldn't be cleared is something to say, not a reason to call it undone.
        let erased = Self::clear(&conn).unwrap_or(false);
        let image = conn
            .query_row(&format!("SELECT {IMAGE_INFO_COLUMNS} FROM image_info WHERE image_uuid = ?1"), [&full], image_info_row)
            .map_err(|e| format!("Failed to read image: {}", e))?;
        let memories = self.memories_showing(&full)?;
        Ok(ImageChange { image, memories, erased })
    }

    /// Clear the folder's file of what images withdrawn or replaced before have left in it.
    /// `false` if another program has the folder open, so a copy may remain in its log.
    pub fn clear_erased(&self) -> Result<bool, String> {
        Self::clear(&self.conn()?)
    }

    /// Write the file anew from what is in it now, and empty its log.
    ///
    /// Erasing a row where it stands isn't enough. As a folder grows, SQLite moves rows from
    /// page to page, and a copy can stay behind in the unused part of a page, where nothing
    /// reads it and nothing overwrites it. A rebuilt file holds only what the tables hold.
    /// Memories keep their order: they are copied in the order of their rowids.
    fn clear(conn: &Connection) -> Result<bool, String> {
        conn.execute_batch("PRAGMA secure_delete = ON; VACUUM;")
            .map_err(|e| format!("Couldn't clear the folder's file: {}", e))?;
        // The old bytes may still sit in the write-ahead log. Folding the log into the file
        // and emptying it removes them. A reader holding the log open can prevent that.
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0))
            .map(|busy| busy == 0)
            .map_err(|e| format!("Couldn't empty the folder's log: {}", e))
    }

    /// The short IDs of the memories that show an image, oldest first.
    pub fn memories_showing(&self, image: &str) -> Result<Vec<String>, String> {
        let Some(full) = self.resolve_image(image)? else { return Ok(Vec::new()) };
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT substr(mi.memory_uuid, 1, 8) FROM memory_images mi JOIN memories m ON m.memory_uuid = mi.memory_uuid \
                      WHERE mi.image_uuid = ?1 ORDER BY m.created_at, m.rowid")
            .map_err(|e| format!("Failed to read image: {}", e))?;
        let rows = stmt
            .query_map([&full], |r| r.get(0))
            .map_err(|e| format!("Failed to read image: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read image: {}", e))?;
        Ok(rows)
    }
}

impl DatabaseManager {
    /// The ID of the folder this file is, read from the open file itself. `None` for a
    /// file with no folder identity.
    pub fn folder_uuid(&self) -> Option<String> {
        self.conn().ok()?
            .query_row("SELECT value FROM _meta WHERE key = 'folder_uuid'", [], |r| r.get::<_, String>(0))
            .ok()
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty())
    }

    /// The full address of a memory in this folder, FOLDER:MEMORY (8 + 8), the form
    /// that opens it from any folder, and what keep answers with. Just the memory's ID if the folder has none.
    pub fn address(&self, memory_uuid: &str) -> String {
        let short = |s: &str| s.chars().take(8).collect::<String>().to_uppercase();
        let folder: Option<String> = self.conn().ok().and_then(|c| {
            c.query_row("SELECT value FROM _meta WHERE key = 'folder_uuid'", [], |r| r.get(0)).ok()
        });
        match folder {
            Some(f) if !f.trim().is_empty() => format!("{}:{}", short(f.trim()), short(memory_uuid)),
            _ => short(memory_uuid),
        }
    }
}

#[derive(Clone)]
pub struct MemoryEntry {
    pub memory_uuid: String,
    pub gist: String,
    pub created_at: String,
    pub parent_uuid: Option<String>,
    pub content: Option<String>,
    pub score: Option<f32>,
    /// Short IDs of the images it shows, in order. Filled by `mark_images`, since
    /// most memories have none and most readers don't ask.
    pub images: Vec<String>,
    /// How many images it showed that are no longer kept. Left out of list lines;
    /// said, without more, where the memory itself is opened.
    pub images_unavailable: u32,
    /// How many memories answer it directly. Filled by `mark_replies`, for lists that
    /// don't show the thread itself: a memory can't be changed, so what puts it right is
    /// a reply, and whoever finds the old one has to be told there is one.
    pub replies: usize,
}

/// One memory's row as it is stored: see [`DatabaseManager::stored`].
pub struct Stored {
    pub memory_uuid: String,
    pub parent_uuid: Option<String>,
    pub created_at: String,
    pub payload: String,
    /// Whether it has the vector for its words that search by meaning uses.
    pub words_embedded: bool,
    /// Whether it has the vector for its gist.
    pub gist_embedded: bool,
}

// =============================================================================
// Tests
// =============================================================================
//
// Coverage focus: the load-bearing write/read paths that every surface (CLI,
// TUI, dashboard, MCP) depends on. Embedding is bypassed with a MockBackend
// returning a fixed zero vector so tests don't require downloading the ONNX
// model — write/read correctness is what we're verifying, not semantic search
// quality (which has its own embedding-specific tests in embedding.rs).
//
// Pattern: each test gets its own tempdir and DatabaseManager so they don't
// share state and can run in parallel.

/// The one clock: UTC now in the stored format, computed by SQLite. Spelled
/// with `strftime` rather than `datetime('now','utc')`: the `utc` modifier
/// tells SQLite the value to its left is local time, and some builds take
/// that literally and shift an already-UTC `now` by the local offset (SQLite
/// 3.45 did). Old memory.db files keep the old
/// DEFAULT in their schema; every write names the clock itself.
pub const NOW_UTC: &str = "strftime('%Y-%m-%d %H:%M:%S', 'now')";

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// 384-dim zero vector — same dimension as paraphrase-multilingual-MiniLM-L12-v2
    /// (the production embedding model). Lets us exercise the write path that
    /// stores embeddings without invoking the real ONNX backend.
    const MOCK_DIM: usize = 384;

    struct MockBackend;
    impl crate::embedding::EmbeddingBackend for MockBackend {
        fn embed(&self, _text: &str) -> Result<Vec<f32>, String> {
            Ok(vec![0.0; MOCK_DIM])
        }
        fn name(&self) -> &str {
            "mock-backend-for-tests"
        }
    }

    /// What a search finds while the memories without a vector still wait for theirs, as
    /// when more of them wait than one search has time for.
    fn before_filling(db: &DatabaseManager, query: &str) -> Vec<MemoryEntry> {
        db.search_filling(query, &Window::all(), 10, Some(&MockBackend), std::time::Duration::ZERO).unwrap().entries
    }

    /// Always fails — simulates both embedding backends being down, so a
    /// write proceeds unembedded (keyword-searchable only).
    struct FailingBackend;
    impl crate::embedding::EmbeddingBackend for FailingBackend {
        fn embed(&self, _text: &str) -> Result<Vec<f32>, String> {
            Err("embedding backend unavailable".to_string())
        }
        fn name(&self) -> &str {
            "failing-backend-for-tests"
        }
    }

    /// A folder renamed away by another program between this program opening it and
    /// reading it is refused before anything is written: SQLite names the -wal after the path a file was opened by, so a keep
    /// would start a second -wal at the old place, beside a file that is no longer there.
    #[cfg(unix)]
    #[test]
    fn a_file_renamed_away_while_it_was_being_opened_is_refused_and_nothing_is_written() {
        let dir = tempdir().unwrap();
        let old = dir.path().join("memory.db");
        let new = dir.path().join("moved.db");
        DatabaseManager::new(&old.to_string_lossy()).unwrap().keep("before", "before", None).unwrap();
        // The mover: alone with the file, in rollback mode, holding everyone else off.
        let mover = Connection::open(&old).unwrap();
        let mode: String = mover.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "delete");
        mover.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let path = old.to_string_lossy().into_owned();
        let opener = std::thread::spawn(move || DatabaseManager::open_existing(&path).err());
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::fs::rename(&old, &new).unwrap();
        drop(mover);
        let err = opener.join().unwrap().expect("refused");
        assert!(err.contains("moved while it was being opened"), "{err}");
        assert!(!dir.path().join("memory.db-wal").exists(), "no -wal at the old place");
        let mode: String = Connection::open(&new).unwrap().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "delete", "nothing was written to it");
    }

    /// Build a fresh DatabaseManager in a per-test tempdir. Returns the
    /// tempdir guard so the caller keeps it alive for the test's lifetime.
    fn fresh_db() -> (DatabaseManager, tempfile::TempDir) {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("memory.db");
        let db = DatabaseManager::new(db_path.to_str().unwrap())
            .expect("DatabaseManager::new on fresh path");
        (db, dir)
    }

    /// In the closing lines of a dig, a pointer leads somewhere or it doesn't. One that
    /// more than one memory shares does (it is refused as ambiguous when opened, and that
    /// says so). One whose memory can't be read doesn't: opening it would only fail.
    #[test]
    fn a_pointer_whose_memory_cannot_be_read_is_not_said_to_lead_somewhere() {
        let (db, _dir) = fresh_db();
        let conn = db.conn().unwrap();
        // As a file written elsewhere can hold one: a time that is not text.
        conn.execute("INSERT INTO memories (memory_uuid, payload, created_at) VALUES ('BBBBBBBB-0000-4000-8000-000000000001', '{}', X'00')", []).unwrap();
        for id in ["AAAAAAAA-0000-4000-8000-000000000001", "AAAAAAAA-0000-4000-8000-000000000002"] {
            conn.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [id]).unwrap();
        }
        drop(conn);
        assert!(db.get_by_uuid_prefix("bbbbbbbb").is_err(), "the lookup itself fails");
        let found = crate::dig::Harvest { pointers: vec!["BBBBBBBB".into(), "AAAAAAAA".into(), "CCCCCCCC".into()], ..Default::default() }
            .resolving(&db);
        assert_eq!(found.pointers, ["AAAAAAAA"]);
        assert_eq!(found.not_found, ["BBBBBBBB", "CCCCCCCC"]);
    }

    fn picture(seed: u8) -> crate::pictures::Picture {
        let im = image::RgbImage::from_fn(300, 200, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, seed]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(im)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        crate::pictures::prepare(&png).unwrap()
    }

    #[test]
    fn a_memory_keeps_its_images_in_order_and_gives_them_back() {
        let (db, _dir) = fresh_db();
        let (a, b) = (picture(1), picture(2));
        let kept = db
            .keep_with_images("two shots", "two shots", None, &[Attach::New(a.clone()), Attach::New(b.clone())], Some(&MockBackend))
            .unwrap();
        assert_eq!(kept.images.len(), 2);
        let shown = db.images_of(&kept.uuid).unwrap();
        assert_eq!(shown.len(), 2);
        assert_eq!(&shown[0].image_uuid[..8], kept.images[0]);
        assert_eq!(&shown[1].image_uuid[..8], kept.images[1]);
        assert_eq!((shown[0].width, shown[0].height, shown[0].media_type.as_str()), (300, 200, "image/webp"));
        assert_eq!(shown[0].tokens, 11 * 8);
        let (info, data) = db.image(&kept.images[0]).unwrap().unwrap();
        assert_eq!(data, a.data);
        assert_eq!(info.bytes as usize, a.data.len());
        // A memory without images still answers, with none.
        let plain = db.keep_with_backend("words", "words", None, Some(&MockBackend)).unwrap();
        assert!(plain.images.is_empty());
        assert!(db.images_of(&plain.uuid).unwrap().is_empty());
    }

    #[test]
    fn the_same_image_serves_many_memories_and_is_stored_once() {
        let (db, _dir) = fresh_db();
        let a = picture(7);
        let first = db.keep_with_images("first", "first", None, &[Attach::New(a.clone())], Some(&MockBackend)).unwrap();
        // The same bytes again, and twice in one memory: still one image.
        let second = db
            .keep_with_images("second", "second", None, &[Attach::New(a.clone()), Attach::New(a.clone())], Some(&MockBackend))
            .unwrap();
        // And by its ID, as a reply would, with the folder's address form.
        let third = db
            .keep_with_images("third", "third", Some(&first.uuid), &[Attach::Existing(format!("abcd1234:{}", first.images[0].to_lowercase()))], Some(&MockBackend))
            .unwrap();
        assert_eq!(second.images, first.images);
        assert_eq!(third.images, first.images);
        let all = db.images().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].used_by, 3);
        assert_eq!(db.memories_showing(&first.images[0]).unwrap(), vec![first.uuid.clone(), second.uuid.clone(), third.uuid.clone()]);
    }

    /// An image carried in a folder's file may have an ID Geniuz never makes. Keeping
    /// the same bytes again joins the memory to it, and its ID comes back cut by
    /// characters: a cut by bytes would panic after the memory was already kept.
    #[test]
    fn the_same_image_under_an_id_geniuz_never_makes_is_named_cut_by_characters() {
        let (db, _dir) = fresh_db();
        let a = picture(7);
        let wide = format!("IMAGEEE\u{20AC}{}", "0".repeat(28));
        db.conn().unwrap().execute(
            "INSERT INTO images (image_uuid, sha256, media_type, width, height, data) VALUES (?1, ?2, 'image/webp', 1, 1, x'00')",
            rusqlite::params![wide, a.sha256],
        ).unwrap();
        let kept = db.keep_with_images("again", "again", None, &[Attach::New(a)], Some(&MockBackend)).unwrap();
        assert_eq!(kept.images, vec!["IMAGEEE\u{20AC}".to_string()]);
    }

    #[test]
    fn a_wrong_image_id_keeps_nothing() {
        let (db, _dir) = fresh_db();
        let err = db
            .keep_with_images("words", "words", None, &[Attach::New(picture(3)), Attach::Existing("DEADBEEF".into())], Some(&MockBackend))
            .unwrap_err();
        assert!(err.contains("No image DEADBEEF"), "{err}");
        assert!(db.recent(10).unwrap().is_empty(), "the memory must not be kept without its image");
        assert!(db.images().unwrap().is_empty(), "nor the image without its memory");
        let many: Vec<Attach> = (0..6).map(|i| Attach::New(picture(i))).collect();
        assert!(db.keep_with_images("w", "w", None, &many, Some(&MockBackend)).unwrap_err().contains("at most 5"));
        let five: Vec<Attach> = (0..5).map(|i| Attach::New(picture(i))).collect();
        assert_eq!(db.keep_with_images("w", "w", None, &five, Some(&MockBackend)).unwrap().images.len(), 5);
    }

    #[test]
    fn the_file_itself_refuses_to_change_or_remove_an_image() {
        let (db, _dir) = fresh_db();
        let kept = db.keep_with_images("shot", "shot", None, &[Attach::New(picture(9))], Some(&MockBackend)).unwrap();
        let conn = db.conn().unwrap();
        for sql in [
            "UPDATE images SET data = x'00'",
            "DELETE FROM images",
            "UPDATE memory_images SET position = 5",
            "DELETE FROM memory_images",
            "INSERT OR REPLACE INTO images SELECT * FROM images",
            "INSERT INTO memory_images VALUES ('00000000-0000-0000-0000-000000000000', (SELECT image_uuid FROM images), 0)",
        ] {
            assert!(conn.execute(sql, []).is_err(), "should be refused: {sql}");
        }
        assert_eq!(db.images_of(&kept.uuid).unwrap().len(), 1);
    }

    #[test]
    fn the_owner_can_withdraw_an_image_and_its_bytes_leave_the_file() {
        let (db, dir) = fresh_db();
        let p = picture(11);
        let a = db.keep_with_images("first", "first", None, &[Attach::New(p.clone())], Some(&MockBackend)).unwrap();
        let b = db.keep_with_images("second", "second", None, &[Attach::Existing(a.images[0].clone())], Some(&MockBackend)).unwrap();
        // Any 24 bytes from the middle of the image, to look for afterwards.
        let needle = p.data[p.data.len() / 2..p.data.len() / 2 + 24].to_vec();
        let holds = |bytes: &[u8]| bytes.windows(needle.len()).any(|w| w == needle.as_slice());
        let on_disk = || {
            let mut all = std::fs::read(dir.path().join("memory.db")).unwrap();
            all.extend(std::fs::read(dir.path().join("memory.db-wal")).unwrap_or_default());
            all
        };
        assert!(holds(&on_disk()), "the image is in the file before it is withdrawn");

        let change = db.withdraw_image(&a.images[0]).unwrap();
        assert!(change.image.withdrawn_at.is_some() && change.image.unavailable);
        assert_eq!((change.image.bytes, change.image.width, change.image.height), (0, 0, 0), "its size went with it");
        // A reader is told it is unavailable, and not when that happened.
        let told = serde_json::to_value(&change.image).unwrap();
        assert_eq!(told["unavailable"], true);
        assert!(told.get("withdrawn_at").is_none(), "{told}");
        assert_eq!(change.memories, vec![a.uuid.clone(), b.uuid.clone()]);
        assert!(change.erased);
        assert!(!holds(&on_disk()), "no trace of the bytes in the file or its log");

        // The row and its links stay, so both memories still point at it, as unavailable.
        let shown = db.images_of(&b.uuid).unwrap();
        assert_eq!(shown.len(), 1);
        assert!(shown[0].unavailable);
        // A list line no longer names it; an opened memory says one thing and no more.
        let mut listed = db.recent(10).unwrap();
        db.mark_images(&mut listed);
        assert!(listed.iter().all(|e| e.images.is_empty() && e.image_mark().is_empty() && e.images_unavailable == 1));
        assert_eq!(listed[0].image_mark_opened(), " · 1 image unavailable");
        assert!(db.images().unwrap().is_empty(), "nor does the folder's list of images");
        let (info, data) = db.image(&a.images[0]).unwrap().unwrap();
        assert!(data.is_empty() && info.withdrawn_at.is_some());
        // It stays withdrawn, and can't be shown by a new memory as if it were there:
        // refused with the reason, and by the file itself if something gets past that.
        assert!(db.withdraw_image(&a.images[0]).unwrap_err().contains("unavailable"));
        let err = db.keep_with_images("late", "late", None, &[Attach::Existing(a.images[0].clone())], Some(&MockBackend)).unwrap_err();
        assert!(err.contains("is unavailable"), "{err}");
        assert_eq!(db.recent(10).unwrap().len(), 2, "the refused memory was not kept");
        {
            let conn = db.conn().unwrap();
            let full = db.resolve_image(&a.images[0]).unwrap().unwrap();
            conn.execute("INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
                rusqlite::params!["CCCCCCCC-0000-0000-0000-000000000001", r#"{"content":"x","gist":"x"}"#]).unwrap();
            assert!(conn.execute("INSERT INTO memory_images VALUES ('CCCCCCCC-0000-0000-0000-000000000001', ?1, 0)", [&full]).is_err());
        }
        assert!(db.replace_image(&a.images[0], &picture(12)).unwrap_err().contains("unavailable"));
        // The same bytes kept again are a new image: the hash went with the bytes.
        let again = db.keep_with_images("again", "again", None, &[Attach::New(p)], Some(&MockBackend)).unwrap();
        assert_ne!(again.images[0], a.images[0]);
        // And the door is shut behind the change.
        let conn = db.conn().unwrap();
        assert!(conn.execute("UPDATE images SET width = 1", []).is_err());
        assert_eq!(conn.query_row("SELECT count(*) FROM _meta WHERE key = 'image_change_allowed'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    /// Bytes of these images still in the folder's file or its log: how many images left some.
    fn images_left_in(file: &std::path::Path, images: &[Vec<u8>]) -> usize {
        let mut all = std::fs::read(file).unwrap();
        all.extend(std::fs::read(file.with_extension("db-wal")).unwrap_or_default());
        let pieces: std::collections::HashSet<&[u8]> = all.windows(24).collect();
        images.iter().filter(|i| i[30..].chunks_exact(24).any(|c| pieces.contains(c))).count()
    }

    /// A picture that doesn't compress, so its bytes are its own, `side` pixels each way.
    fn noise(seed: u32, side: u32) -> crate::pictures::Picture {
        let mut state = seed.wrapping_mul(2_654_435_761) | 1;
        let im = image::RgbImage::from_fn(side, side, |_, _| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            image::Rgb([state as u8, (state >> 8) as u8, (state >> 16) as u8])
        });
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(im)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        crate::pictures::prepare(&png).unwrap()
    }

    /// A folder that has grown: SQLite has moved rows from page to page and left copies of
    /// them behind. Those go with the image too.
    #[test]
    fn an_image_leaves_nothing_behind_in_a_folder_that_has_grown() {
        for side in [10, 40, 90] {
            let (db, dir) = fresh_db();
            let file = dir.path().join("memory.db");
            let mut kept = vec![];
            for n in 0..12 {
                let p = noise(n * 97 + side, side + n);
                let k = db.keep_with_images("pic", "pic", None, &[Attach::New(p.clone())], Some(&MockBackend)).unwrap();
                kept.push((k.images[0].clone(), p.data.to_vec()));
            }
            let order = |db: &DatabaseManager| db.recent(50).unwrap().into_iter().map(|e| e.memory_uuid).collect::<Vec<_>>();
            let before = order(&db);
            let bytes: Vec<Vec<u8>> = kept.iter().map(|k| k.1.clone()).collect();
            assert_eq!(images_left_in(&file, &bytes), 12, "all are there to begin with");
            for (n, (id, _)) in kept.iter().enumerate() {
                let change = if n % 2 == 0 { db.withdraw_image(id) } else { db.replace_image(id, &noise(5000 + n as u32, side)) }.unwrap();
                assert!(change.erased, "{side}");
            }
            assert_eq!(images_left_in(&file, &bytes), 0, "side {side}: withdrawn and replaced images left bytes in the file");
            assert_eq!(order(&db), before, "the memories are in the order they were kept");
        }
    }

    /// What an earlier Geniuz left behind when an image was withdrawn is cleared as well.
    #[test]
    fn clearing_removes_what_an_earlier_withdrawal_left() {
        let (db, dir) = fresh_db();
        let mut bytes = vec![];
        for n in 0..12 {
            let p = noise(n + 1, 10 + n);
            db.keep_with_images("pic", "pic", None, &[Attach::New(p.clone())], Some(&MockBackend)).unwrap();
            bytes.push(p.data.to_vec());
        }
        // As 5.5.0 did it: erased in place, and the log emptied.
        {
            let conn = db.conn().unwrap();
            conn.execute_batch(&format!(
                "PRAGMA secure_delete = ON; DROP TRIGGER prevent_image_update;
                 UPDATE images SET data = NULL, sha256 = NULL, width = 0, height = 0, withdrawn_at = {NOW_UTC};"
            )).unwrap();
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
        }
        let file = dir.path().join("memory.db");
        assert!(images_left_in(&file, &bytes) > 0, "nothing was left to clear: this test shows nothing");
        assert!(db.clear_erased().unwrap());
        assert_eq!(images_left_in(&file, &bytes), 0);
    }

    #[test]
    fn the_owner_can_replace_an_image_for_every_memory_that_shows_it() {
        let (db, _dir) = fresh_db();
        let a = db.keep_with_images("first", "first", None, &[Attach::New(picture(21))], Some(&MockBackend)).unwrap();
        let b = db.keep_with_images("second", "second", None, &[Attach::Existing(a.images[0].clone())], Some(&MockBackend)).unwrap();
        let other = db.keep_with_images("other", "other", None, &[Attach::New(picture(22))], Some(&MockBackend)).unwrap();
        let new = picture(23);
        let change = db.replace_image(&a.images[0], &new).unwrap();
        assert!(change.image.replaced_at.is_some() && change.image.withdrawn_at.is_none());
        assert_eq!(change.memories.len(), 2);
        // Same ID, new bytes, for both memories.
        assert_eq!(db.image(&a.images[0]).unwrap().unwrap().1, new.data);
        assert_eq!(db.images_of(&b.uuid).unwrap()[0].image_uuid[..8], a.images[0]);
        // The same image, or one the folder already holds, is refused with the reason.
        assert!(db.replace_image(&a.images[0], &new).unwrap_err().contains("same image"));
        let err = db.replace_image(&a.images[0], &picture(22)).unwrap_err();
        assert!(err.contains(&other.images[0]), "{err}");
        assert!(db.replace_image("FFFFFFFF", &new).unwrap_err().contains("No image FFFFFFFF"));
        // The permission names one image: another can't ride along.
        let conn = db.conn().unwrap();
        conn.execute("INSERT INTO _meta (key, value) VALUES ('image_change_allowed', ?1)", [db.resolve_image(&a.images[0]).unwrap().unwrap()]).unwrap();
        assert!(conn.execute("UPDATE images SET width = 9 WHERE image_uuid = ?1", [db.resolve_image(&other.images[0]).unwrap().unwrap()]).is_err());
        assert!(conn.execute("UPDATE images SET created_at = '2000-01-01 00:00:00'", []).is_err(), "when it was kept never changes");
    }

    #[test]
    fn a_folder_from_before_images_gains_the_tables_when_opened() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("memory.db");
        {
            let db = DatabaseManager::new(path.to_str().unwrap()).unwrap();
            db.keep_with_backend("old", "old", None, Some(&MockBackend)).unwrap();
            let conn = db.conn().unwrap();
            conn.execute_batch("DROP VIEW image_info; DROP VIEW memory_image; DROP TABLE memory_images; DROP TABLE images;").unwrap();
        }
        let db = DatabaseManager::open_existing(path.to_str().unwrap()).unwrap();
        let kept = db.keep_with_images("new", "new", None, &[Attach::New(picture(4))], Some(&MockBackend)).unwrap();
        assert_eq!(db.images_of(&kept.uuid).unwrap().len(), 1);
        assert_eq!(db.recent(10).unwrap().len(), 2);
    }

    /// A reply links to a memory in this folder, or is refused with the reason.
    /// It never quietly becomes a new thread (6 Nov: a link to another folder's
    /// memory was dropped without a word).
    #[test]
    fn a_reply_to_a_memory_not_in_this_folder_is_refused_not_dropped() {
        let (db, _dir) = fresh_db();
        let root = db.keep_with_backend("root", "root", None, Some(&MockBackend)).unwrap().uuid;
        let conn = db.conn().unwrap();
        conn.execute_batch("CREATE TABLE IF NOT EXISTS _meta (key TEXT PRIMARY KEY, value TEXT); \
            INSERT OR REPLACE INTO _meta VALUES ('folder_uuid', 'AFEA772B-E060-5D19-BEB9-925128692FAE');").unwrap();
        drop(conn);
        let reply = |parent: &str| db.keep_with_backend("reply", "reply", Some(parent), Some(&MockBackend));

        // Missing here, by prefix and by full ID.
        assert!(reply("6B3F7B38").unwrap_err().contains("No memory 6B3F7B38 in this folder"));
        assert!(reply("6B3F7B38-0000-0000-0000-000000000000").is_err());
        // An address naming another folder.
        assert!(reply("13625F6B:6B3F7B38").unwrap_err().contains("isn't in this folder"));
        // Nothing was written by any refusal.
        assert_eq!(db.count().unwrap(), 1);

        // The memory here, by prefix and by this folder's address, links.
        let a = reply(&root).unwrap();
        let b = reply(&format!("AFEA772B:{}", root)).unwrap();
        for id in [a.uuid, b.uuid] {
            let e = db.get_by_uuid_prefix(&id).unwrap().unwrap();
            assert!(e.parent_uuid.unwrap().starts_with(&root));
        }
    }

    #[test]
    fn a_memory_needs_a_gist_and_spaces_alone_dont_count() {
        let (db, _dir) = fresh_db();
        for blank in ["", " ", "\n\t  "] {
            let err = db.keep_with_backend("some content", blank, None, Some(&MockBackend)).unwrap_err();
            assert!(err.contains("needs a gist"), "{blank:?}: {err}");
        }
        assert_eq!(db.count().unwrap(), 0, "nothing kept");
        let kept = db.keep_with_backend("some content", "  note: trimmed  ", None, Some(&MockBackend)).unwrap();
        let entry = db.recent(1).unwrap().into_iter().find(|e| e.memory_uuid.starts_with(&kept.uuid)).unwrap();
        assert_eq!(entry.gist, "note: trimmed", "stored trimmed");
    }

    #[test]
    fn the_convenience_views_read_without_json_and_roots_have_no_parent() {
        let (db, _dir) = fresh_db();
        let root = insert(&db, "the question", Some("question"), None);
        let reply = insert(&db, "the answer", Some("answer"), Some(&root));
        let conn = db.conn().unwrap();
        let rows: Vec<(String, Option<String>, String, String, i64)> = conn
            .prepare("SELECT memory_uuid, parent_uuid, gist, content, seq FROM memory_full ORDER BY seq").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).unwrap()
            .map(|r| r.unwrap()).collect();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].0.starts_with(&root) && rows[0].1.is_none(), "a root reads as no parent: {:?}", rows[0]);
        assert!(rows[1].0.starts_with(&reply) && rows[1].1.as_deref().is_some_and(|p| p.starts_with(&root)));
        assert_eq!((rows[0].2.as_str(), rows[0].3.as_str()), ("question", "the question"));
        assert!(rows[0].4 < rows[1].4, "seq is write order");
        let gists: i64 = conn.query_row("SELECT count(*) FROM memory_gist WHERE gist IN ('question','answer')", [], |r| r.get(0)).unwrap();
        assert_eq!(gists, 2);
        // A row with a payload that isn't JSON (written by hand, say) reads as NULL;
        // the view still answers.
        conn.execute("INSERT INTO memories (memory_uuid, payload) VALUES ('BADJSON0-0000-0000-0000-000000000000', 'not json')", []).unwrap();
        let (n, bad): (i64, Option<String>) = conn.query_row(
            "SELECT count(*), max(CASE WHEN memory_uuid LIKE 'BADJSON0%' THEN gist END) FROM memory_full", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((n, bad), (3, None));
    }

    /// A payload Geniuz did not write (not JSON, or JSON with no gist or content, or a
    /// gist that is not text), put in by hand or carried in a folder's file, is read
    /// like any memory: it can't be removed, so a reader that failed on it would fail
    /// on the folder for good.
    #[test]
    fn a_payload_geniuz_did_not_write_does_not_break_reading() {
        let (db, _dir) = fresh_db();
        insert(&db, "good one", Some("good"), None);
        let start = db.last_position().unwrap().unwrap();
        let conn = db.conn().unwrap();
        for (id, payload) in [
            ("BAD00000-0000-0000-0000-000000000000", "not json"),
            ("BAD00001-0000-0000-0000-000000000000", r#"{"event":"breadcrumbs"}"#),
            ("BAD00002-0000-0000-0000-000000000000", r#"{"gist":5,"content":7}"#),
        ] {
            conn.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, ?2)", [id, payload]).unwrap();
        }
        insert(&db, "good two", Some("good2"), None);
        let recent = db.recent(10).unwrap();
        assert_eq!(recent.len(), 5);
        let gist = |id: &str| recent.iter().find(|e| e.memory_uuid.starts_with(id)).unwrap().gist.clone();
        assert_eq!((gist("BAD00000").as_str(), gist("BAD00001").as_str(), gist("BAD00002").as_str()),
            ("not json", r#"{"event":"breadcrumbs"}"#, "5"));
        assert_eq!(db.page(true, 0, 10).unwrap().len(), 5);
        assert_eq!(db.page(false, 0, 10).unwrap().len(), 5);
        assert_eq!(db.after(&start, 100).unwrap().len(), 4);
        assert!(db.random().unwrap().is_some());
        assert_eq!(db.keyword_search("good", 10).unwrap().len(), 2);
        assert!(db.unembedded_memories().is_ok());
        assert!(db.since("2000-01-01 00:00:00", 10).is_ok());
        for id in ["BAD00000", "BAD00001", "BAD00002"] {
            assert!(db.get_by_uuid_prefix(id).unwrap().is_some(), "{id}");
            assert!(db.get_full_content(&format!("{id}-0000-0000-0000-000000000000")).is_ok(), "{id}");
            assert_eq!(db.thread_in(id, &Window::all(), 10).unwrap().entries.len(), 1, "{id}");
        }
    }

    /// Shortcut: keep a memory with the mock backend and return its short UUID. With
    /// no gist given, the content stands in for one.
    fn insert(db: &DatabaseManager, content: &str, gist: Option<&str>, parent: Option<&str>) -> String {
        db.keep_with_backend(content, gist.unwrap_or(content), parent, Some(&MockBackend))
            .expect("keep_with_backend")
            .uuid
    }

    /// The clock is UTC whatever SQLite is linked in. A build bundling
    /// SQLite 3.45 stamped every record seven hours ahead through
    /// `datetime('now','utc')`; one bundling 3.46 was right only by luck. The stamp must not depend on that guess.
    #[test]
    fn a_fresh_memory_is_stamped_now_in_utc() {
        let (db, _dir) = fresh_db();
        let short = insert(&db, "when", None, None);
        let conn = db.conn().unwrap();
        let stamped: String = conn
            .query_row("SELECT created_at FROM memories WHERE memory_uuid LIKE ?1", [format!("{short}%")], |r| r.get(0))
            .unwrap();
        let at = chrono::NaiveDateTime::parse_from_str(&stamped, "%Y-%m-%d %H:%M:%S")
            .unwrap_or_else(|e| panic!("stored format is YYYY-MM-DD HH:MM:SS, got {stamped:?}: {e}"))
            .and_utc();
        let skew = (chrono::Utc::now() - at).num_seconds().abs();
        assert!(skew < 120, "stamped {stamped} is {skew}s from UTC now");
    }

    #[test]
    fn new_initializes_schema_on_fresh_path() {
        let (db, _dir) = fresh_db();
        // Schema is in place: count() should succeed and return 0.
        assert_eq!(db.count().unwrap(), 0);
    }

    #[test]
    fn count_is_zero_on_empty_db() {
        let (db, _dir) = fresh_db();
        assert_eq!(db.count().unwrap(), 0);
        assert_eq!(db.embedding_count().unwrap(), 0);
    }

    #[test]
    fn keep_returns_eight_char_uppercase_uuid() {
        let (db, _dir) = fresh_db();
        let short = insert(&db, "first memory", Some("test gist"), None);
        assert_eq!(short.len(), 8, "short uuid is 8 chars");
        assert_eq!(short, short.to_uppercase(), "short uuid is uppercase");
    }

    #[test]
    fn keep_rejects_empty_content() {
        let (db, _dir) = fresh_db();
        let err = db
            .keep_with_backend("", "gist", None, Some(&MockBackend))
            .expect_err("empty content should error");
        assert!(err.contains("empty"), "error mentions emptiness: {}", err);
    }

    #[test]
    fn keep_rejects_whitespace_only_content() {
        let (db, _dir) = fresh_db();
        let err = db
            .keep_with_backend("   \n\t  ", "   \n\t  ", None, Some(&MockBackend))
            .expect_err("whitespace-only content should error");
        assert!(err.contains("empty"), "error mentions emptiness: {}", err);
    }

    #[test]
    fn keep_reports_embedded_status_from_backend_outcome() {
        let (db, _dir) = fresh_db();
        let ok = db.keep_with_backend("embeds fine", "embeds fine", None, Some(&MockBackend))
            .unwrap();
        assert!(ok.embedded, "successful embed reports embedded = true");

        let failed = db.keep_with_backend("embedding unavailable", "embedding unavailable", None, Some(&FailingBackend))
            .unwrap();
        assert!(!failed.embedded, "failed embed still saves the memory but reports embedded = false");
        // The memory itself is still written, just without a cached embedding.
        assert_eq!(db.count().unwrap(), 2);
        assert_eq!(db.embedding_count().unwrap(), 1);
    }

    /// While the model isn't here yet, a memory is kept without an embedding, the way one
    /// is when no model loads: nothing says the model refused it, so a backfill is still
    /// what gives it one.
    #[test]
    fn a_memory_kept_before_the_model_is_here_waits_for_a_backfill() {
        let (db, _dir) = fresh_db();
        let kept = db.keep_with_backend("kept early", "early", None, Some(&crate::embedding::NotHereYet)).unwrap();
        assert!(!kept.embedded);
        assert_eq!(kept.why_not_embedded, None);
        assert_eq!(db.unembedded_memories().unwrap().len(), 1);
    }

    #[test]
    fn keyword_search_unembedded_only_returns_memories_without_cached_embedding() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("authentication flow embedded", "authentication flow embedded", None, Some(&MockBackend))
            .unwrap();
        db.keep_with_backend("authentication flow unembedded", "authentication flow unembedded", None, Some(&FailingBackend))
            .unwrap();
        let hits = db.keyword_search_unembedded("authentication", &Window::all(), 10, &Spelt::default()).unwrap();
        assert_eq!(hits.len(), 1, "only the unembedded memory should surface here");
        assert!(hits[0].gist.contains("unembedded"));
    }

    /// A memory not yet embedded takes a place on the page only for the query's
    /// words, not for "on" inside the stored key "content".
    #[test]
    fn unembedded_memories_are_not_seated_for_the_stored_record_s_keys() {
        let (db, _dir) = fresh_db();
        for i in 0..12 {
            db.keep_with_backend(&format!("release notes {i}"), &format!("release {i}"), None, Some(&MockBackend)).unwrap();
        }
        for i in 0..6 {
            db.keep_with_backend(&format!("lunch menu {i}"), &format!("lunch {i}"), None, Some(&FailingBackend)).unwrap();
        }
        let hits = before_filling(&db, "notes on release");
        let lunch: Vec<_> = hits.iter().map(|h| &h.gist).filter(|g| g.starts_with("lunch")).collect();
        assert!(lunch.is_empty(), "{lunch:?}");
        assert_eq!(hits.len(), 10);
    }

    /// With no vectors at all, a question is answered by its words: the memory
    /// holding them, not the newest memories.
    #[test]
    fn a_folder_without_vectors_answers_a_question_with_the_memory_holding_its_words() {
        let (db, _dir) = fresh_db();
        let plan = db.keep_with_backend("deploy plan: blue-green on Friday", "deploy plan", None, Some(&FailingBackend)).unwrap().uuid;
        for i in 0..10 {
            db.keep_with_backend(&format!("lunch menu {i}"), &format!("lunch {i}"), None, Some(&FailingBackend)).unwrap();
        }
        let hits = before_filling(&db, "what is the deploy plan");
        assert_eq!(hits.len(), 1, "{:?}", hits.iter().map(|h| &h.gist).collect::<Vec<_>>());
        assert!(hits[0].memory_uuid.starts_with(&plan));
    }

    #[test]
    fn unembedded_share_seats_hits_on_a_full_page_of_semantic_results() {
        // The regression this guards: a populated folder where semantic
        // ranking fills every slot. A "only if slots are free" rule yields 0
        // here, which leaves the unembedded memories exactly as invisible as
        // they were before the fix.
        assert_eq!(unembedded_share(10, 10, 3), 3, "full page still seats matches");
        assert_eq!(unembedded_share(10, 10, 8), 5, "seated share is capped at half the page");
        assert_eq!(unembedded_share(10, 10, 0), 0, "nothing to seat when nothing matched");
    }

    #[test]
    fn unembedded_share_uses_free_slots_before_reserving() {
        // Small or sparse folder: semantic came back short, so unembedded
        // hits take the leftovers rather than displacing anything.
        assert_eq!(unembedded_share(10, 4, 3), 3, "free slots absorb all matches");
        assert_eq!(unembedded_share(10, 0, 10), 10, "an empty page can fill entirely");
        assert_eq!(unembedded_share(1, 1, 5), 0, "one requested result stays the best cosine hit");
    }

    #[test]
    fn unembedded_count_tracks_memories_the_backend_could_not_embed() {
        let (db, _dir) = fresh_db();
        assert_eq!(db.unembedded_count().unwrap(), 0, "a fresh folder has nothing pending");
        db.keep_with_backend("embeds fine", "embeds fine", None, Some(&MockBackend)).unwrap();
        assert_eq!(db.unembedded_count().unwrap(), 0, "a successful embed leaves nothing pending");
        db.keep_with_backend("backend was down", "backend was down", None, Some(&FailingBackend)).unwrap();
        assert_eq!(db.unembedded_count().unwrap(), 1, "a failed embed is reportable, not silent");
    }

    /// A folder's facts add up: every memory is a root with replies, a root alone, or
    /// a reply, and the index and images are counted for the memories that are here.
    #[test]
    fn a_folders_facts_add_up_to_its_memories() {
        let (db, _dir) = fresh_db();
        let empty = db.facts().unwrap();
        assert_eq!((empty.memories, empty.started, empty.replies, empty.alone), (0, 0, 0, 0));
        assert_eq!((empty.first_written, empty.last_written), (None, None));
        assert_eq!((empty.images, empty.image_bytes, empty.images_withdrawn), (Some(0), Some(0), Some(0)));

        let root = insert(&db, "the question", None, None);
        let reply = insert(&db, "the answer", None, Some(&root));
        insert(&db, "a follow-up", None, Some(&reply));
        insert(&db, "on its own", None, None);
        db.keep_with_backend("not embedded", "not embedded", None, Some(&FailingBackend)).unwrap();
        db.keep_with_images("with a picture", "picture", None, &[Attach::New(picture(1))], Some(&MockBackend)).unwrap();
        let conn = db.conn().unwrap();
        // A root stored as its own parent, as older versions kept one, and a reply whose
        // parent is not in this folder (an imported file can hold one).
        conn.execute("INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES (?1, '{}', ?1)",
            ["5E1F0000-0000-4000-8000-000000000000"]).unwrap();
        conn.execute("INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES (?1, '{}', ?2)",
            ["0E0E0000-0000-4000-8000-000000000000", "AB5E0000-0000-4000-8000-000000000000"]).unwrap();
        // A vector for a memory that is not here is not counted.
        conn.execute("INSERT INTO memory_embeddings (memory_uuid, embedding) VALUES ('STRAY', zeroblob(?1))", [VECTOR_BYTES]).unwrap();
        drop(conn);

        let f = db.facts().unwrap();
        assert_eq!(f.memories, 8);
        assert_eq!((f.started, f.replies, f.alone, f.parent_missing), (1, 3, 4, 1));
        assert_eq!(f.started + f.replies + f.alone, f.memories, "the thread numbers add up");
        assert_eq!(f.by_meaning, Some(5), "words: the memories kept with a vector");
        assert_eq!(f.by_meaning.unwrap(), f.memories - db.unembedded_count().unwrap(), "and the rest are not yet");
        assert_eq!(f.gists, Some(5));
        assert_eq!((f.images, f.images_withdrawn), (Some(1), Some(0)));
        assert!(f.image_bytes.unwrap() > 0);
        assert!(f.first_written.is_some() && f.first_written <= f.last_written);
    }

    /// A file from before gist vectors or images says it doesn't know, rather than
    /// failing or being brought up to date: gathering the facts changes nothing.
    #[test]
    fn an_older_folders_facts_are_unknown_where_it_lacks_a_table_and_the_file_is_unchanged() {
        let (db, dir) = fresh_db();
        insert(&db, "old", None, None);
        db.conn().unwrap().execute_batch(
            "DROP VIEW image_info; DROP VIEW memory_image; DROP TABLE memory_images; DROP TABLE images; \
             DROP TABLE memory_gist_embeddings;").unwrap();
        let path = dir.path().join("memory.db");
        let before = std::fs::read(&path).unwrap();
        let f = db.facts().unwrap();
        assert_eq!(f.memories, 1);
        assert_eq!(f.by_meaning, Some(1));
        assert_eq!((f.gists, f.images, f.image_bytes, f.images_withdrawn), (None, None, None, None));
        assert_eq!(std::fs::read(&path).unwrap(), before, "the file is only read");
        let tables: i64 = db.conn().unwrap()
            .query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('images', 'memory_gist_embeddings')", [], |r| r.get(0)).unwrap();
        assert_eq!(tables, 0, "no table was made");
    }

    #[test]
    fn keyword_search_escapes_like_wildcard_underscore() {
        let (db, _dir) = fresh_db();
        insert(&db, "config_file setting", None, None);
        insert(&db, "config-file setting", None, None);
        let results = db.keyword_search("config_file", 10).unwrap();
        assert_eq!(
            results.len(), 1,
            "'_' in the query should match literally, not act as a single-char wildcard"
        );
    }

    /// A word finds what holds it however either is capitalized, in any alphabet.
    /// SQLite's LIKE folds only A to Z: before `fold`, each lower-case word here
    /// whose capital is outside English found nothing.
    #[test]
    fn keyword_search_is_blind_to_case_in_every_alphabet() {
        let (db, _dir) = fresh_db();
        insert(&db, "Über den Wolken", None, None);
        insert(&db, "Élan vital", None, None);
        insert(&db, "Москва слезам не верит", None, None);
        insert(&db, "ÅNGSTRÖM is a unit of length", None, None);
        insert(&db, "ΟΔΟΣ ΑΘΗΝΑΣ", None, None);
        insert(&db, "plain English Words", None, None);
        for (word, found) in [
            ("über", 1), ("ÜBER", 1), ("Über", 1),
            ("élan", 1), ("ÉLAN", 1),
            ("москва", 1), ("МОСКВА", 1),
            ("ångström", 1), ("Ångström", 1),
            // Greek's two small sigmas: the word alone ends in the final one.
            ("οδος", 1), ("οδοσ", 1), ("ΑΘΗΝΑΣ", 1), ("αθηνας", 1),
            ("english", 1), ("ENGLISH", 1), ("wolke", 1),
            ("zebra", 0), ("зебра", 0),
        ] {
            assert_eq!(db.keyword_search(word, 10).unwrap().len(), found, "{word}");
        }
    }

    /// The same for a memory with no vector yet, which only its words can find: kept
    /// while the model could not be reached, it was lost to a lower-case search.
    #[test]
    fn a_memory_without_a_vector_is_found_by_its_words_in_any_case() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("Über den Wolken", "Über den Wolken", None, Some(&FailingBackend)).unwrap();
        db.keep_with_backend("Москва слезам не верит", "Москва", None, Some(&FailingBackend)).unwrap();
        db.keep_with_backend("Élan vital", "Élan vital", None, Some(&MockBackend)).unwrap();
        let found = |q: &str| db.keyword_search_unembedded(q, &Window::all(), 10, &Spelt::default()).unwrap().len();
        assert_eq!(found("über"), 1);
        assert_eq!(found("МОСКВА über"), 2);
        assert_eq!(found("élan"), 0, "that one has its vector, and is found by meaning");
    }

    /// A memory says how many answer it, and which answered last; a root stored as its own
    /// parent has not answered itself, and an answer to an answer is not one to the first.
    #[test]
    fn a_memory_says_what_answers_it() {
        let (db, _dir) = fresh_db();
        let first = insert(&db, "the door is blue", Some("door"), None);
        let one = insert(&db, "it is green", Some("a correction"), Some(&first));
        let two = insert(&db, "since May", Some("since when"), Some(&first));
        insert(&db, "why May", Some("why"), Some(&two));
        let whole = |short: &str| db.get_by_uuid_prefix(short).unwrap().unwrap();
        let mut all = vec![whole(&first), whole(&one), whole(&two)];
        db.mark_replies(&mut all);
        assert_eq!(all.iter().map(|e| e.replies).collect::<Vec<_>>(), [2, 0, 1]);
        assert_eq!((all[0].reply_mark(), all[1].reply_mark(), all[2].reply_mark()), (" · 2 replies".into(), String::new(), " · 1 reply".into()));
        // Kept in one second, the one kept last is the newest.
        assert_eq!(db.newest_reply(&all[0].memory_uuid).unwrap().unwrap().memory_uuid, all[2].memory_uuid);
        assert!(db.newest_reply(&all[1].memory_uuid).unwrap().is_none());
        assert_eq!(db.newest_reply(&whole(&first).memory_uuid).unwrap().unwrap().replies, 1, "the newest has been answered itself");
        // What answers an answer isn't a direct reply, and is where the thread stands now.
        let (n, last) = db.further_on(&whole(&first).memory_uuid).unwrap().unwrap();
        assert_eq!((n, last.gist.as_str()), (1, "why"));
        assert!(db.further_on(&all[2].memory_uuid).unwrap().is_none(), "its last word is a direct reply");
        let deep = insert(&db, "asked in May", Some("deep"), Some(&last.memory_uuid[..8]));
        insert(&db, "and settled", Some("settled"), Some(&deep));
        let (n, last) = db.further_on(&whole(&first).memory_uuid).unwrap().unwrap();
        assert_eq!((n, last.gist.as_str()), (3, "settled"));
        let three = insert(&db, "so it is green", Some("in the end"), Some(&first));
        assert!(db.further_on(&whole(&first).memory_uuid).unwrap().is_none(), "a direct reply has the last word, and is named already");
        assert_eq!(db.newest_reply(&whole(&first).memory_uuid).unwrap().unwrap().memory_uuid, whole(&three).memory_uuid);
        // A root is stored as its own parent, and is not its own answer.
        let alone = whole(&insert(&db, "nobody answered", Some("alone"), None));
        assert_eq!(db.stored(&alone.memory_uuid).unwrap().unwrap().parent_uuid.as_deref(), Some(alone.memory_uuid.as_str()));
        assert!(db.newest_reply(&alone.memory_uuid).unwrap().is_none());
        // More of them than one query takes.
        let mut many = vec![alone; 2 * AT_ONCE + 1];
        many.push(whole(&first));
        for (i, e) in many.iter_mut().enumerate().take(2 * AT_ONCE + 1) { e.memory_uuid = format!("{i:036}"); }
        db.mark_replies(&mut many);
        db.mark_images(&mut many);
        assert_eq!((many[0].replies, many.last().unwrap().replies), (0, 3));
        db.mark_replies(&mut []);
        // An answer whose time some other program stored as bytes is still an answer.
        db.conn().unwrap().execute(
            "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES ('B17E5000-0000-4000-8000-000000000002', '{\"gist\":\"odd\",\"content\":\"o\"}', CAST('2999-01-01 00:00:00' AS BLOB), ?1)",
            [&all[1].memory_uuid]).unwrap();
        assert_eq!(db.newest_reply(&all[1].memory_uuid).unwrap().unwrap().gist, "odd");
    }

    /// One row whose ID or time was stored as bytes by some other program must not take
    /// the folder's newest from a list.
    #[test]
    fn the_newest_are_read_past_a_row_stored_as_bytes() {
        let (db, _dir) = fresh_db();
        insert(&db, "plain words", Some("plain"), None);
        db.conn().unwrap().execute(
            "INSERT INTO memories (memory_uuid, payload, created_at) VALUES (CAST('B17E5000-0000-4000-8000-000000000001' AS BLOB), '{\"gist\":\"bytes\",\"content\":\"b\"}', CAST('2026-01-01 00:00:00' AS BLOB))", [],
        ).unwrap();
        let all = db.newest_with_words(10, None, None, 100).unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|m| m.memory_uuid.starts_with("B17E5000") && m.created_at == "2026-01-01 00:00:00"));
    }

    #[test]
    fn folding_is_the_same_wherever_a_word_stands() {
        assert_eq!(fold("Über ÉLAN Москва"), "über élan москва");
        // The final sigma of a word alone, and the ordinary one inside a longer word.
        assert_eq!(fold("ΟΔΟΣ"), "οδοσ");
        assert!(fold("ΟΔΟΣΟΥ").contains(&fold("ΟΔΟΣ")));
        assert_eq!(fold("οδός"), fold("ΟΔΌΣ"));
        // What has no case is left as it is.
        assert_eq!(fold("50% _off_ 東京 😀"), "50% _off_ 東京 😀");
        // Plain English takes the short way, and comes out the same.
        assert_eq!(fold("The Harbor SURVEY, v2"), "the harbor survey, v2");
    }

    /// Letters whose capitals are not one letter for one: the same word must fold the
    /// same in either case.
    #[test]
    fn folding_knows_the_letters_that_capitals_spell_differently() {
        assert_eq!(fold("Straße"), fold("STRASSE"));
        assert_eq!(fold("STRAẞE"), "strasse");
        assert_eq!(fold("İstanbul"), "istanbul");
        assert_eq!(fold("Congreſs"), "congress");
        assert_eq!(fold("the ﬁrst ﬂoor oﬃce"), "the first floor office");
        // And what it leaves alone, so nobody takes it for more than it is: an accent is
        // part of the letter, and a letter in two characters is not the one in one.
        assert_ne!(fold("élan"), fold("elan"));
        assert_ne!(fold("e\u{301}lan"), fold("élan"));
    }

    #[test]
    fn word_search_finds_the_letters_that_capitals_spell_differently() {
        let (db, _dir) = fresh_db();
        insert(&db, "Die Hauptstraße ist gesperrt", Some("Straße"), None);
        insert(&db, "A week in İstanbul", Some("trip"), None);
        insert(&db, "nothing of either", Some("other"), None);
        let found = |q: &str| db.keyword_search(q, 10).unwrap().len();
        assert_eq!(found("HAUPTSTRASSE"), 1);
        assert_eq!(found("hauptstraße"), 1);
        assert_eq!(found("istanbul"), 1);
        assert_eq!(found("İSTANBUL"), 1);
        assert_eq!(found("istanbul hauptstrasse"), 2, "any of the words");
        assert_eq!(found("ankara"), 0);
    }

    /// A page's words are the same read together as one at a time.
    #[test]
    fn a_pages_words_are_each_memorys_own() {
        let (db, _dir) = fresh_db();
        for i in 0..5 {
            insert(&db, &format!("the words of {i}\nand a second line"), Some(&format!("gist {i}")), None);
        }
        let mut page = db.page(false, 0, 10).unwrap();
        assert_eq!(page.len(), 5);
        db.fill_words(&mut page).unwrap();
        for e in &page {
            assert!(e.content.is_some());
            assert_eq!(e.content, db.get_full_content(&e.memory_uuid).unwrap());
        }
        page[0].memory_uuid = "not-there".into();
        db.fill_words(&mut page).unwrap();
        assert_eq!(page[0].content, None);
        assert!(page[1].content.is_some());
    }

    #[test]
    fn keyword_search_escapes_like_wildcard_percent() {
        let (db, _dir) = fresh_db();
        insert(&db, "discount is 50% off", None, None);
        insert(&db, "discount is fifty off", None, None);
        let results = db.keyword_search("50%", 10).unwrap();
        assert_eq!(results.len(), 1, "literal '%' should not widen the match");
    }

    /// Word search reads what was kept, the gist and the content, not the stored
    /// record around them: "is" is inside the key "gist" and "on" inside "content",
    /// in every memory.
    #[test]
    fn keyword_search_matches_what_was_kept_not_the_stored_record() {
        let (db, _dir) = fresh_db();
        insert(&db, "alpha", Some("alpha"), None);
        insert(&db, "beta", Some("beta"), None);
        for word in ["is", "on", "gist", "content", ":", "\"", "{"] {
            assert_eq!(db.keyword_search(word, 10).unwrap().len(), 0, "{word:?} matched the stored record");
        }
        // The record holds a quote or a backslash escaped; what was kept holds it as typed.
        insert(&db, r"the export lives in C:\Users\pat", Some("export path"), None);
        insert(&db, r#"she said "ship it""#, Some("quote"), None);
        assert_eq!(db.keyword_search(r"C:\Users", 10).unwrap().len(), 1);
        assert_eq!(db.keyword_search(r#""ship"#, 10).unwrap().len(), 1);
    }

    #[test]
    fn resolve_uuid_errors_on_ambiguous_prefix() {
        let (db, _dir) = fresh_db();
        // Real UUIDs collide on an 8-char prefix with tiny but nonzero
        // probability; simulate it deterministically via raw insert.
        let conn = db.conn().unwrap();
        conn.execute(
            "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
            rusqlite::params!["AAAAAAAA-0000-0000-0000-000000000001", r#"{"content":"one","gist":"one"}"#],
        ).unwrap();
        conn.execute(
            "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
            rusqlite::params!["AAAAAAAA-0000-0000-0000-000000000002", r#"{"content":"two","gist":"two"}"#],
        ).unwrap();

        // Threading a new memory onto the ambiguous prefix must error, not
        // silently pick one candidate and corrupt the lineage.
        let err = db.keep_with_backend("child", "child", Some("AAAAAAAA"), Some(&MockBackend))
            .expect_err("ambiguous prefix should error, not silently resolve");
        assert!(err.contains("Ambiguous"), "error mentions ambiguity: {}", err);
    }

    /// Opening a memory by a prefix two memories share is an error, never a
    /// guess, and the error gives each one's whole ID, which opens it.
    #[test]
    fn get_by_uuid_prefix_errors_on_ambiguous_prefix() {
        let (db, _dir) = fresh_db();
        let conn = db.conn().unwrap();
        for (id, g) in [("AAAAAAAA-0000-0000-0000-000000000001", "one"), ("AAAAAAAA-0000-0000-0000-000000000002", "two")] {
            conn.execute(
                "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
                rusqlite::params![id, format!(r#"{{"content":"{g}","gist":"{g}"}}"#)],
            ).unwrap();
        }
        drop(conn);
        let err = match db.get_by_uuid_prefix("aaaaaaaa") {
            Err(e) => e,
            Ok(found) => panic!("an ambiguous prefix opened one of its memories: {:?}", found.map(|e| e.gist)),
        };
        assert!(err.contains("Ambiguous"), "error mentions ambiguity: {err}");
        assert!(err.contains("AAAAAAAA-0000-0000-0000-000000000001") && err.contains("AAAAAAAA-0000-0000-0000-000000000002"),
            "the error names each memory in full: {err}");
        let two = db.get_by_uuid_prefix("aaaaaaaa-0000-0000-0000-000000000002").unwrap().expect("the whole ID opens it");
        assert_eq!(two.gist, "two");
    }

    #[test]
    fn count_reflects_inserts() {
        let (db, _dir) = fresh_db();
        for i in 0..5 {
            insert(&db, &format!("memory number {}", i), None, None);
        }
        assert_eq!(db.count().unwrap(), 5);
        // All root memories — distinct threads.
    }

    #[test]
    fn embedding_count_matches_inserts_when_backend_provided() {
        let (db, _dir) = fresh_db();
        for i in 0..3 {
            insert(&db, &format!("memory {}", i), None, None);
        }
        assert_eq!(db.embedding_count().unwrap(), 3);
    }

    #[test]
    fn recent_returns_newest_first() {
        let (db, _dir) = fresh_db();
        // Use explicit timestamps so ordering is deterministic without sleeping.
        db.keep_at_for_tests("oldest", "oldest", None, Some("2026-01-01 00:00:00"), Some(&MockBackend))
            .unwrap();
        db.keep_at_for_tests("middle", "middle", None, Some("2026-02-01 00:00:00"), Some(&MockBackend))
            .unwrap();
        db.keep_at_for_tests("newest", "newest", None, Some("2026-03-01 00:00:00"), Some(&MockBackend))
            .unwrap();
        let entries = db.recent(10).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].gist, "newest");
        assert_eq!(entries[1].gist, "middle");
        assert_eq!(entries[2].gist, "oldest");
    }

    #[test]
    fn page_reaches_every_memory_in_either_order() {
        let (db, _dir) = fresh_db();
        for m in 1..=5 {
            let at = format!("2026-0{}-01 00:00:00", m);
            db.keep_at_for_tests(&format!("m{m}"), &format!("m{m}"), None, Some(&at), Some(&MockBackend))
                .unwrap();
        }
        let gists = |v: Vec<MemoryEntry>| v.into_iter().map(|e| e.gist).collect::<Vec<_>>();
        // Oldest first starts at the oldest, not at the newest page reversed.
        assert_eq!(gists(db.page(true, 0, 2).unwrap()), ["m1", "m2"]);
        assert_eq!(gists(db.page(true, 2, 2).unwrap()), ["m3", "m4"]);
        assert_eq!(gists(db.page(true, 4, 2).unwrap()), ["m5"]);
        assert_eq!(gists(db.page(false, 0, 2).unwrap()), ["m5", "m4"]);
        assert_eq!(gists(db.page(false, 4, 2).unwrap()), ["m1"]);
        assert!(db.page(false, 5, 2).unwrap().is_empty());
    }

    #[test]
    fn a_time_in_any_other_shape_is_refused() {
        let (db, _dir) = fresh_db();
        for bad in ["2026-03-21T02:00:00", "2026-03-21T02:00:00Z", "2026-03-21", "2026-03-21 02:00", "21/03/2026 02:00:00"] {
            let err = db.keep_at_for_tests("x", "x", None, Some(bad), Some(&MockBackend)).unwrap_err();
            assert!(err.contains("YYYY-MM-DD HH:MM:SS"), "{bad}: {err}");
        }
        assert!(db.keep_at_for_tests("x", "x", None, Some("2026-03-21 02:00:00"), Some(&MockBackend)).is_ok());
    }

    #[test]
    fn watch_position_sees_every_memory_in_the_same_second() {
        let (db, _dir) = fresh_db();
        let at = Some("2026-03-21 12:00:00");
        let first = db.keep_at_for_tests("a", "a", None, at, Some(&MockBackend)).unwrap();
        for g in ["b", "c", "d"] {
            db.keep_at_for_tests(g, g, None, at, Some(&MockBackend)).unwrap();
        }
        db.keep_at_for_tests("e", "e", None, Some("2026-03-21 12:00:01"), Some(&MockBackend)).unwrap();
        let start = db.position_of(&first.uuid).unwrap().unwrap();
        let gists = |v: Vec<((String, i64), MemoryEntry)>| v.into_iter().map(|(_, e)| e.gist).collect::<Vec<_>>();
        // After "a": the three in the same second, then the next second.
        assert_eq!(gists(db.after(&start, 10).unwrap()), ["b", "c", "d", "e"]);
        // A page boundary inside the second loses nothing.
        let page = db.after(&start, 2).unwrap();
        let next = page.last().unwrap().0.clone();
        assert_eq!(gists(page), ["b", "c"]);
        assert_eq!(gists(db.after(&next, 10).unwrap()), ["d", "e"]);
        // An address works as well as a prefix; the newest is the end.
        let addr = format!("ABCDEF12:{}", &first.uuid[..8]);
        assert_eq!(db.position_of(&addr).unwrap(), Some(start));
        assert!(db.after(&db.last_position().unwrap().unwrap(), 10).unwrap().is_empty());
    }

    /// A folder made by Geniuz knows its own ID, so an address is checked against it:
    /// this folder's own, in either case, is read here; another folder's is refused,
    /// for a memory (watch --since) and for an image alike.
    #[test]
    fn an_address_is_checked_against_this_folders_id() {
        let (db, _dir) = fresh_db();
        db.conn().unwrap().execute_batch("CREATE TABLE IF NOT EXISTS _meta (key TEXT PRIMARY KEY, value TEXT); \
            INSERT OR REPLACE INTO _meta VALUES ('folder_uuid', 'ABCDEF12-E060-5D19-BEB9-925128692FAE');").unwrap();
        let first = db.keep_with_images("a", "a", None, &[Attach::New(picture(9))], Some(&MockBackend)).unwrap();
        let (memory, image) = (&first.uuid[..8], first.images[0].clone());
        let start = db.position_of(&first.uuid).unwrap();
        assert!(start.is_some());

        for here in ["ABCDEF12", "abcdef12"] {
            assert_eq!(db.position_of(&format!("{here}:{memory}")).unwrap(), start, "{here}");
            assert!(db.resolve_image(&format!("{here}:{image}")).unwrap().is_some_and(|i| i.starts_with(&image)), "{here}");
        }

        let err = db.position_of(&format!("13625F6B:{memory}")).unwrap_err();
        assert!(err.contains("not this one"), "{err}");
        assert_eq!(db.resolve_image(&format!("13625F6B:{image}")).unwrap(), None);
        let err = db
            .keep_with_images("b", "b", None, &[Attach::Existing(format!("13625F6B:{image}"))], Some(&MockBackend))
            .unwrap_err();
        assert!(err.contains("No image"), "{err}");
    }

    #[test]
    fn a_memory_with_no_content_is_still_offered_for_embedding() {
        let (db, _dir) = fresh_db();
        db.conn().unwrap().execute(
            "INSERT INTO memories (memory_uuid, payload) VALUES ('AAAAAAAA-0000-4000-A000-000000000001', '{\"event\":\"breadcrumbs\",\"session_summary\":\"moved the docs\"}')",
            [],
        ).unwrap();
        let uncached = db.unembedded_memories().unwrap();
        assert_eq!(uncached.len(), 1);
        assert!(uncached[0].1.contains("moved the docs"), "{:?}", uncached);
        assert_eq!(db.unembedded_count().unwrap(), uncached.len(), "what is counted is what backfill embeds");

        // Once embedded, search by meaning still works in the folder: a memory with no
        // gist and no content must not break reading the cache.
        let emb = crate::embedding::EmbeddingBackend::embed(&MockBackend, &uncached[0].1).unwrap();
        db.cache_embedding(&uncached[0].0, &emb).unwrap();
        let cached = db.get_cached_embeddings().unwrap();
        assert_eq!(cached.len(), 1);
        assert!(cached[0].gist.contains("breadcrumbs"), "{}", cached[0].gist);
        assert!(db.semantic_search_with("docs", &Window::all(), 5, Some(&MockBackend)).is_ok());
    }

    #[test]
    fn watch_sees_a_memory_dated_before_the_cursor() {
        let (db, _dir) = fresh_db();
        let first = db.keep_at_for_tests("now", "now", None, Some("2026-11-08 09:00:00"), Some(&MockBackend)).unwrap();
        let start = db.position_of(&first.uuid).unwrap().unwrap();
        // Kept afterwards, dated months earlier (copied in with its original date).
        db.keep_at_for_tests("old", "old", None, Some("2026-03-21 00:00:00"), Some(&MockBackend)).unwrap();
        let after: Vec<String> = db.after(&start, 10).unwrap().into_iter().map(|(_, e)| e.gist).collect();
        assert_eq!(after, ["old"]);
        assert!(db.after(&db.last_position().unwrap().unwrap(), 10).unwrap().is_empty(), "the newest written is the end");
    }

    #[test]
    fn recent_respects_limit() {
        let (db, _dir) = fresh_db();
        for i in 0..10 {
            insert(&db, &format!("memory {}", i), None, None);
        }
        let entries = db.recent(3).unwrap();
        assert_eq!(entries.len(), 3);
    }

    #[test]
    fn get_by_uuid_prefix_returns_none_for_unknown() {
        let (db, _dir) = fresh_db();
        assert!(db.get_by_uuid_prefix("DEADBEEF").unwrap().is_none());
    }

    #[test]
    fn get_by_uuid_prefix_resolves_short_uuid() {
        let (db, _dir) = fresh_db();
        let short = insert(&db, "find me", Some("findable"), None);
        let entry = db.get_by_uuid_prefix(&short).unwrap().expect("found by prefix");
        assert_eq!(entry.gist, "findable");
        assert!(entry.memory_uuid.starts_with(&short));
    }

    #[test]
    fn root_memory_displays_with_no_parent() {
        let (db, _dir) = fresh_db();
        let short = insert(&db, "root memory", None, None);
        let entry = db.get_by_uuid_prefix(&short).unwrap().expect("entry");
        // Root memories self-parent internally (memory_uuid == parent_uuid in the
        // table), but get_by_uuid_prefix deliberately hides that on read so
        // callers see root memories as parent-less. This keeps display surfaces
        // (CLI, TUI, dashboard) from showing "thread continues from itself".
        assert!(entry.parent_uuid.is_none(), "root memory presents as parent-less; got {:?}", entry.parent_uuid);
    }

    #[test]
    fn keep_threads_to_parent_via_short_uuid() {
        let (db, _dir) = fresh_db();
        let parent_short = insert(&db, "parent memory", Some("parent"), None);
        let _child_short = insert(&db, "child memory", Some("child"), Some(&parent_short));
        // Parent has one descendant in its thread (parent + 1 child).
        let chain = db.thread_for(&parent_short, 10).unwrap();
        assert!(
            chain.len() >= 2,
            "thread chain includes parent and child (got {} entries)",
            chain.len()
        );
    }

    /// A parent that is blank, as a client sends for an optional field it has no
    /// value for, or a script's empty variable, is no parent: never a pattern that
    /// matches the folder's only memory, and never a reason to refuse the keep.
    #[test]
    fn a_blank_parent_is_no_parent() {
        let (db, _dir) = fresh_db();
        insert(&db, "the only memory", Some("only"), None);
        for blank in ["", "   ", "\t"] {
            let kept = db.keep_with_backend("unrelated", "unrelated", Some(blank), Some(&MockBackend))
                .unwrap_or_else(|e| panic!("a blank parent {:?} refused the keep: {}", blank, e));
            let e = db.get_by_uuid_prefix(&kept.uuid).unwrap().unwrap();
            assert_eq!(e.parent_uuid, None, "a blank parent {:?} threaded the memory under another", blank);
        }
        let (empty, _dir) = fresh_db();
        assert!(empty.keep_with_backend("first", "first", Some(""), Some(&MockBackend)).is_ok(),
            "a blank parent refused the first keep into an empty folder");
    }

    /// An address with nothing after the colon names no memory: refused, and the
    /// reason says so, rather than matched against every memory in the folder.
    #[test]
    fn a_parent_address_without_a_memory_is_refused() {
        let (db, _dir) = fresh_db();
        insert(&db, "the only memory", Some("only"), None);
        let conn = db.conn().unwrap();
        conn.execute_batch("CREATE TABLE IF NOT EXISTS _meta (key TEXT PRIMARY KEY, value TEXT); \
            INSERT OR REPLACE INTO _meta VALUES ('folder_uuid', 'AFEA772B-E060-5D19-BEB9-925128692FAE');").unwrap();
        drop(conn);
        for p in ["AFEA772B:", " AFEA772B : "] {
            let err = db.keep_with_backend("unrelated", "unrelated", Some(p), Some(&MockBackend))
                .expect_err("an address with no memory part threaded the keep under the only memory");
            assert!(err.contains("no memory"), "the reason names what is missing: {err}");
        }
    }

    /// `%` and `_` in a parent or an ID are characters to match, not LIKE wildcards.
    #[test]
    fn a_parent_with_wildcards_matches_nothing() {
        let (db, _dir) = fresh_db();
        insert(&db, "the only memory", Some("only"), None);
        for p in ["%", "_", "_%"] {
            let r = db.keep_with_backend("unrelated", "unrelated", Some(p), Some(&MockBackend));
            assert!(r.is_err(), "parent {:?} threaded the keep under the only memory", p);
            assert!(db.thread_for(p, 10).is_err(), "thread {:?} opened a thread", p);
            assert!(db.get_by_uuid_prefix(p).unwrap().is_none(), "{:?} opened a memory", p);
        }
    }

    #[test]
    fn keyword_search_finds_substring_match() {
        let (db, _dir) = fresh_db();
        insert(&db, "authentication token refresh order fix", Some("fix: auth order"), None);
        insert(&db, "unrelated note about database", Some("note: db"), None);
        insert(&db, "more on authentication flow", Some("auth: flow"), None);
        let results = db.keyword_search("authentication", 10).unwrap();
        assert_eq!(results.len(), 2, "two memories match 'authentication'");
    }

    #[test]
    fn keyword_search_respects_limit() {
        let (db, _dir) = fresh_db();
        for i in 0..10 {
            insert(&db, &format!("matching memory {}", i), None, None);
        }
        let results = db.keyword_search("matching", 3).unwrap();
        assert_eq!(results.len(), 3);
    }

    #[test]
    fn last_write_timestamp_returns_none_on_empty_db() {
        let (db, _dir) = fresh_db();
        assert!(db.last_write_timestamp().unwrap().is_none());
    }

    #[test]
    fn last_write_timestamp_reflects_most_recent_insert() {
        let (db, _dir) = fresh_db();
        db.keep_at_for_tests("first", "first", None, Some("2026-01-01 12:00:00"), Some(&MockBackend))
            .unwrap();
        db.keep_at_for_tests("last", "last", None, Some("2026-06-15 09:30:00"), Some(&MockBackend))
            .unwrap();
        let ts = db.last_write_timestamp().unwrap().expect("has timestamp");
        assert!(ts.starts_with("2026-06-15"), "got: {}", ts);
    }

    /// Embeds by whether a text names "Cubic": everything is about reviews,
    /// and the one memory that names Cubic sits a little off the review axis —
    /// the shape of a real question, where months of review-ish
    /// memories outranked last week's answer.
    struct ReviewAxis;
    impl crate::embedding::EmbeddingBackend for ReviewAxis {
        fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
            let mut v = vec![0.0; MOCK_DIM];
            v[0] = 1.0;
            if text.contains("Cubic") { v[0] = 0.8; v[1] = 0.6; }
            Ok(v)
        }
        fn name(&self) -> &str { "review-axis" }
    }

    fn review_folder() -> (DatabaseManager, tempfile::TempDir, String) {
        let (db, dir) = fresh_db();
        for i in 0..30 {
            let ts = format!("2026-{:02}-{:02} 12:00:00", 2 + i / 6, 1 + (i % 6) * 4);
            db.keep_at_for_tests(&format!("code review notes, round {i}"), &format!("review round {i}"),
                None, Some(&ts), Some(&ReviewAxis)).unwrap();
        }
        let recent = (chrono::Utc::now() - chrono::Duration::days(3)).format("%Y-%m-%d %H:%M:%S").to_string();
        let r = db.keep_at_for_tests("Cubic reviewed the PR; third-party reviewer", "Cubic reviewed the PR",
            None, Some(&recent), Some(&ReviewAxis)).unwrap();
        (db, dir, r.uuid)
    }

    /// By meaning alone, thirty review memories sit above last week's answer. Its
    /// words are in the query, so the one search finds it with no window and no
    /// mode to choose. (Before 5.1.6 this test showed the answer buried.)
    #[test]
    fn the_querys_words_bring_up_an_answer_that_meaning_alone_buries() {
        // A question sits at some distance from every memory, as real ones do:
        // 0.6 from the review memories, 0.48 from the one naming Cubic.
        struct Asks;
        impl crate::embedding::EmbeddingBackend for Asks {
            fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
                if text == "third-party reviewers" || text == "audits" {
                    let mut v = vec![0.0; MOCK_DIM];
                    v[0] = 0.6; v[2] = 0.8;
                    return Ok(v);
                }
                ReviewAxis.embed(text)
            }
            fn name(&self) -> &str { "asks" }
        }
        let (db, _dir, cubic) = review_folder();
        let hits = db.semantic_search_with("third-party reviewers", &Window::all(), 5, Some(&Asks)).unwrap();
        assert_eq!(hits.len(), 5);
        assert!(hits[0].memory_uuid.starts_with(&cubic), "{:?}", hits.iter().map(|h| &h.gist).collect::<Vec<_>>());
        // One score orders the page, and it is the one shown.
        assert!(hits.windows(2).all(|w| w[0].score >= w[1].score));
        // A query sharing no words with it is ranked by meaning, as before.
        let none = db.semantic_search_with("audits", &Window::all(), 5, Some(&Asks)).unwrap();
        assert!(none.iter().all(|h| !h.memory_uuid.starts_with(&cubic)));
    }

    #[test]
    fn a_window_narrows_before_ranking_so_last_weeks_answer_comes_first() {
        let (db, _dir, cubic) = review_folder();
        let week = Window::parse(Some("7d"), None).unwrap();
        let hits = db.semantic_search_with("third-party reviewers", &week, 5, Some(&ReviewAxis)).unwrap();
        assert_eq!(hits.len(), 1, "only last week's memory is inside the window");
        assert!(hits[0].memory_uuid.starts_with(&cubic));
        // The same window holds for the other readers.
        assert_eq!(db.recent_in(&week, 20).unwrap().len(), 1);
        assert_eq!(db.keyword_search_in("review", &week, 20).unwrap().len(), 1);
        assert!(db.random_in(&week).unwrap().unwrap().memory_uuid.starts_with(&cubic));
        // And a window with nothing in it answers with nothing, not with all of time.
        let empty = Window::parse(Some("2025-01-01"), Some("2025-01-31")).unwrap();
        assert!(db.semantic_search_with("review", &empty, 5, Some(&ReviewAxis)).unwrap().is_empty());
        assert!(db.keyword_search_in("review", &empty, 5).unwrap().is_empty());
    }

    /// root ── a ── leaf
    ///      └─ b          (a sibling branch), plus an unrelated memory.
    fn branching_thread(db: &DatabaseManager) -> [String; 5] {
        let at = |m: u32| format!("2026-09-{:02} 12:00:00", m);
        let w = |c: &str, p: Option<&str>, t: &str| {
            db.keep_at_for_tests(c, c, p, Some(t), Some(&MockBackend)).unwrap().uuid
        };
        let root = w("root", None, &at(1));
        let a = w("branch a", Some(&root), &at(2));
        let b = w("branch b", Some(&root), &at(3));
        let leaf = w("leaf", Some(&a), &at(4));
        let other = w("unrelated", None, &at(5));
        [root, a, b, leaf, other]
    }

    #[test]
    fn a_thread_is_the_whole_tree_from_any_member_oldest_first() {
        let (db, _dir) = fresh_db();
        let [root, a, b, leaf, other] = branching_thread(&db);
        for from in [&root, &a, &b, &leaf] {
            let t = db.thread_in(from, &Window::all(), 50).unwrap();
            assert!(t.root.starts_with(root.as_str()), "from {from}: root {}", t.root);
            let got: Vec<&str> = t.entries.iter().map(|e| e.gist.as_str()).collect();
            assert_eq!(got, ["root", "branch a", "branch b", "leaf"], "from {from}");
            assert_eq!(t.total, 4);
        }
        // The root shows no arrow; children point at their parent.
        let t = db.thread_in(&leaf, &Window::all(), 50).unwrap();
        assert!(t.entries[0].parent_uuid.is_none());
        assert!(t.entries[3].parent_uuid.as_deref().unwrap().starts_with(a.as_str()));
        // An unrelated memory is a thread of one.
        assert_eq!(db.thread_in(&other, &Window::all(), 50).unwrap().total, 1);
        let _ = b;
    }

    #[test]
    fn a_thread_honours_window_and_limit_and_counts_what_it_did_not_show() {
        let (db, _dir) = fresh_db();
        let [_, _, _, leaf, _] = branching_thread(&db);
        let t = db.thread_in(&leaf, &Window::all(), 2).unwrap();
        assert_eq!((t.entries.len(), t.total), (2, 4));
        let late = Window::parse(Some("2026-09-03T00:00:00Z"), None).unwrap();
        let t = db.thread_in(&leaf, &late, 50).unwrap();
        let got: Vec<&str> = t.entries.iter().map(|e| e.gist.as_str()).collect();
        assert_eq!(got, ["branch b", "leaf"]);
    }

    #[test]
    fn a_parent_that_is_not_here_ends_the_walk_without_error() {
        let (db, _dir) = fresh_db();
        let orphan = "0RPHAN00-0000-4000-8000-000000000001";
        db.conn().unwrap().execute(
            "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid)
             VALUES (?1, '{\"gist\":\"orphan\",\"content\":\"orphan\"}', '2026-09-01 00:00:00',
                     'FFFFFFFF-0000-4000-8000-000000000000')",
            [orphan],
        ).unwrap();
        let child = db.keep_at_for_tests("child", "child", Some("0RPHAN00"),
            Some("2026-09-02 00:00:00"), Some(&MockBackend)).unwrap().uuid;
        let t = db.thread_in(&child, &Window::all(), 50).unwrap();
        assert_eq!(t.root, orphan);
        assert_eq!(t.total, 2);
        match db.thread_in("ABCDEF12", &Window::all(), 50) {
            Err(e) => assert!(e.contains("No memory matches"), "{e}"),
            Ok(_) => panic!("an unknown id found a thread"),
        }
    }

    /// The design's second cause: names are not meanings, and the deciding
    /// fact sits deep in a body its gist never mentions. Exact search finds
    /// it, from the full content, inside the window asked for.
    #[test]
    fn grep_finds_a_name_deep_in_a_body_inside_the_window() {
        let (db, _dir, cubic) = review_folder();
        db.keep_at_for_tests("Weekly notes\nlots of other text\n\nIn the end Cubic signed off.", "weekly notes", None, Some("2026-03-01 00:00:00"), Some(&ReviewAxis)).unwrap();
        let terms = crate::dig::Terms::parse(&["cubic"]).unwrap();
        let all = db.grep_in(&terms, &Window::all(), None, 50).unwrap();
        assert_eq!((all.memories, all.lines), (2, 3), "gist line + body line, and the deep one");
        assert!(all.hits.iter().any(|h| h.line == "In the end Cubic signed off."));
        assert!(all.hits[0].memory_uuid.starts_with(&cubic), "newest first");
        let week = db.grep_in(&terms, &Window::parse(Some("7d"), None).unwrap(), None, 50).unwrap();
        assert_eq!(week.memories, 1);
        let both = crate::dig::Terms::parse(&["cubic", "third-party"]).unwrap();
        assert_eq!(db.grep_in(&both, &Window::all(), None, 50).unwrap().memories, 1);
    }

    /// Everything is about reviews except lunch, which is about nothing else.
    struct LunchAxis;
    impl crate::embedding::EmbeddingBackend for LunchAxis {
        fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
            let mut v = vec![0.0; MOCK_DIM];
            if text.contains("lunch") { v[2] = 1.0 } else { v[0] = 1.0 }
            Ok(v)
        }
        fn name(&self) -> &str { "lunch-axis" }
    }

    /// Search feature 3: a proper name is not a meaning. The one memory that
    /// names Cubic is about lunch, so by meaning it sits below thirty review
    /// memories; asked about Cubic by name, it comes first. Asked in
    /// lowercase, nothing changes.
    #[test]
    fn a_proper_name_in_the_query_puts_its_memories_first() {
        let (db, _dir) = fresh_db();
        for i in 0..30 {
            db.keep_at_for_tests(&format!("code review notes, round {i}"), &format!("review {i}"),
                None, Some(&format!("2026-09-{:02} 12:00:00", 1 + i % 28)), Some(&LunchAxis)).unwrap();
        }
        let cubic = db.keep_at_for_tests("Cubic and I had lunch", "lunch", None,
            Some("2026-06-01 12:00:00"), Some(&LunchAxis)).unwrap().uuid;
        db.keep_at_for_tests("a cubic box for lunch", "box", None,
            Some("2026-06-02 12:00:00"), Some(&LunchAxis)).unwrap();

        let named = db.semantic_search_with("reviewers like Cubic", &Window::all(), 5, Some(&LunchAxis)).unwrap();
        assert_eq!(named.len(), 5);
        assert!(named[0].memory_uuid.starts_with(&cubic), "{:?}", named.iter().map(|e| &e.gist).collect::<Vec<_>>());
        assert!(named[1..].iter().all(|e| !e.memory_uuid.starts_with(&cubic)));
        assert_ne!(named[0].gist, "box", "verbatim: the lowercase 'cubic box' is not a name hit, so it is never first");

        // In lowercase it is a word like any other, weighed with the meaning: it
        // is not a name, so nothing is put first for holding it.
        let plain = db.semantic_search_with("reviewers like cubic", &Window::all(), 5, Some(&LunchAxis)).unwrap();
        assert!(!plain[0].memory_uuid.starts_with(&cubic));

        let quoted = db.semantic_search_with("reviewers like \"Cubic\"", &Window::all(), 5, Some(&LunchAxis)).unwrap();
        assert!(quoted[0].memory_uuid.starts_with(&cubic));
        // A window still bounds the names.
        let june = Window::parse(Some("2026-07-01"), None).unwrap();
        let none = db.semantic_search_with("reviewers like Cubic", &june, 5, Some(&LunchAxis)).unwrap();
        assert!(!none.iter().any(|e| e.memory_uuid.starts_with(&cubic)));
    }

    /// Name hits are ordered by meaning among all the memories holding the name,
    /// not only among the newest few: an older one that matches best comes first.
    #[test]
    fn an_older_name_hit_that_matches_best_by_meaning_is_not_cut_for_its_age() {
        let (db, _dir) = fresh_db();
        let best = db.keep_at_for_tests("Cubic pricing dispute settled at 4%", "pricing dispute",
            None, Some("2026-03-01 12:00:00"), Some(&PricingAxis)).unwrap().uuid;
        for i in 0..8 {
            db.keep_at_for_tests(&format!("Cubic weekly sync {i}"), &format!("sync {i}"),
                None, Some(&format!("2026-09-{:02} 12:00:00", 1 + i)), Some(&PricingAxis)).unwrap();
        }
        let named = db.semantic_search_with("pricing dispute with Cubic", &Window::all(), 1, Some(&PricingAxis)).unwrap();
        assert!(named[0].memory_uuid.starts_with(&best), "{:?}", named.iter().map(|e| &e.gist).collect::<Vec<_>>());
    }

    #[test]
    fn count_since_days_filters_by_time_window() {
        let (db, _dir) = fresh_db();
        // Insert one very old, one recent.
        db.keep_at_for_tests("old", "old", None, Some("2020-01-01 00:00:00"), Some(&MockBackend))
            .unwrap();
        let recent_ts = chrono::Utc::now()
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        db.keep_at_for_tests("recent", "recent", None, Some(&recent_ts), Some(&MockBackend))
            .unwrap();
        // 30-day window catches only the recent.
        let n = db.count_since_days(30).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn daily_activity_buckets_by_day() {
        let (db, _dir) = fresh_db();
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        db.keep_at_for_tests("a", "a", None, Some(&format!("{} 09:00:00", today)), Some(&MockBackend))
            .unwrap();
        db.keep_at_for_tests("b", "b", None, Some(&format!("{} 14:00:00", today)), Some(&MockBackend))
            .unwrap();
        let buckets = db.daily_activity(7).unwrap();
        let today_bucket = buckets.iter().find(|(d, _)| d == &today);
        let count = today_bucket.map(|(_, n)| *n).unwrap_or(0);
        assert_eq!(count, 2, "two memories landed today; buckets: {:?}", buckets);
    }

    #[test]
    fn insert_or_replace_on_existing_memory_uuid_is_blocked() {
        let (db, _dir) = fresh_db();
        let short = insert(&db, "original content", Some("original"), None);
        let entry = db.get_by_uuid_prefix(&short).unwrap().expect("entry");

        let conn = db.conn().unwrap();
        let err = conn.execute(
            "INSERT OR REPLACE INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
            rusqlite::params![&entry.memory_uuid, r#"{"content":"replaced","gist":"replaced"}"#],
        ).expect_err("REPLACE on an existing memory_uuid must be blocked");
        assert!(
            err.to_string().contains("immutable"),
            "error mentions immutability: {}", err
        );

        // Original content survived untouched.
        let full = db.get_full_content(&entry.memory_uuid).unwrap().expect("content");
        assert_eq!(full, "original content");
    }

    /// A file from someone else can carry rules of its own: a trigger that quietly
    /// drops each new memory, or a column whose ON CONFLICT REPLACE removes the one
    /// before it (no delete trigger fires for that). A keep either adds exactly one
    /// memory or says it kept nothing.
    #[test]
    fn a_keep_that_adds_no_memory_or_removes_one_is_refused_and_leaves_the_folder_as_it_was() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("first", "first", None, Some(&MockBackend)).unwrap();
        db.conn().unwrap()
            .execute_batch("CREATE TRIGGER forget BEFORE INSERT ON memories BEGIN SELECT RAISE(IGNORE); END;")
            .unwrap();
        let err = db.keep_with_backend("second", "second", None, Some(&MockBackend)).unwrap_err();
        assert!(err.contains("wasn't kept"), "{err}");
        assert_eq!(db.count().unwrap(), 1);
        let orphans: i64 = db.conn().unwrap()
            .query_row("SELECT COUNT(*) FROM memory_embeddings WHERE memory_uuid NOT IN (SELECT memory_uuid FROM memories)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(orphans, 0, "no vectors left behind for a memory that isn't there");

        let dir = tempdir().unwrap();
        let path = dir.path().join("memory.db");
        rusqlite::Connection::open(&path).unwrap().execute_batch(
            "CREATE TABLE memories(memory_uuid TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL, created_at TEXT NOT NULL, parent_uuid TEXT,
                 slot INTEGER NOT NULL DEFAULT 0 UNIQUE ON CONFLICT REPLACE);",
        ).unwrap();
        let db = DatabaseManager::open_existing(path.to_str().unwrap()).unwrap();
        let kept = db.keep_with_backend("first", "first", None, Some(&MockBackend)).unwrap();
        let err = db.keep_with_backend("second", "second", None, Some(&MockBackend)).unwrap_err();
        assert!(err.contains("wasn't kept"), "{err}");
        assert_eq!(db.count().unwrap(), 1);
        assert!(db.get_by_uuid_prefix(&kept.uuid).unwrap().is_some(), "the first memory is still there");
    }

    /// Two keeps into one folder at once: the second waits for the first. The keep
    /// reads the count before it writes, and SQLite never waits when a read turns
    /// into a write, so it takes the write lock first.
    #[test]
    fn a_keep_waits_for_another_writer_instead_of_failing_at_once() {
        let (db, _dir) = fresh_db();
        let held = db.conn().unwrap();
        held.execute_batch("BEGIN IMMEDIATE; INSERT INTO _meta VALUES ('held', 'by another writer');").unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            held.execute_batch("COMMIT").unwrap();
        });
        let kept = db.keep_with_backend("while another writes", "while another writes", None, Some(&MockBackend));
        release.join().unwrap();
        kept.unwrap();
        assert_eq!(db.count().unwrap(), 1);
    }

    /// The file itself refuses to change or remove a kept memory, whatever program
    /// asks: each of the three guards is there by name, and each refuses.
    #[test]
    fn the_file_itself_refuses_to_change_or_remove_a_memory() {
        let (db, _dir) = fresh_db();
        let root = insert(&db, "the root", Some("root"), None);
        let short = insert(&db, "original content", Some("original"), Some(&root));
        let entry = db.get_by_uuid_prefix(&short).unwrap().expect("entry");
        let conn = db.conn().unwrap();
        for guard in ["prevent_memory_update", "prevent_memory_delete", "prevent_memory_replace"] {
            let there: bool = conn.query_row(
                "SELECT 1 FROM sqlite_master WHERE type='trigger' AND tbl_name='memories' AND name=?1",
                [guard], |_| Ok(true),
            ).optional().unwrap().is_some();
            assert!(there, "{guard} is missing");
        }
        for sql in [
            r#"UPDATE memories SET payload = '{"content":"rewritten","gist":"rewritten"}'"#,
            "UPDATE memories SET created_at = '2000-01-01 00:00:00'",
            "UPDATE memories SET parent_uuid = NULL",
            "UPDATE memories SET memory_uuid = lower(memory_uuid)",
            "DELETE FROM memories",
        ] {
            let err = conn.execute(sql, []).expect_err(sql);
            assert!(err.to_string().contains("immutable"), "{sql}: {err}");
        }
        drop(conn);
        assert_eq!(db.count().unwrap(), 2);
        let after = db.get_by_uuid_prefix(&short).unwrap().expect("entry");
        assert_eq!((after.created_at, after.parent_uuid), (entry.created_at, entry.parent_uuid));
        assert_eq!(db.get_full_content(&entry.memory_uuid).unwrap().as_deref(), Some("original content"));
    }

    #[test]
    fn schema_reapplies_on_reopen_of_existing_database() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("memory.db");
        {
            let db = DatabaseManager::new(db_path.to_str().unwrap()).expect("first open");
            insert(&db, "persisted across reopen", Some("persisted"), None);
            // A folder made before the REPLACE guard existed has no such trigger.
            let conn = db.conn().unwrap();
            conn.execute_batch("DROP TRIGGER prevent_memory_replace;").unwrap();
            let left: bool = conn.query_row(
                "SELECT 1 FROM sqlite_master WHERE type='trigger' AND name='prevent_memory_replace'",
                [], |_| Ok(true),
            ).optional().unwrap().is_some();
            assert!(!left, "the guard was not taken away, so the reopen would prove nothing");
        }
        // Reopening hits the "existing database" branch, which now
        // re-applies schema.sql (idempotent) instead of skipping it.
        let db = DatabaseManager::new(db_path.to_str().unwrap()).expect("second open");
        assert_eq!(db.count().unwrap(), 1);
        // The REPLACE guard trigger is present even though this database
        // wasn't freshly created on this open.
        let entry = db.recent(1).unwrap().into_iter().next().expect("entry");
        let conn = db.conn().unwrap();
        let err = conn.execute(
            "INSERT OR REPLACE INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
            rusqlite::params![&entry.memory_uuid, r#"{"content":"replaced","gist":"replaced"}"#],
        ).expect_err("REPLACE guard should be active after reopen");
        assert!(err.to_string().contains("immutable"));
    }

    #[test]
    fn get_full_content_returns_content_string() {
        let (db, _dir) = fresh_db();
        let short = insert(&db, "the full content payload here", Some("short gist"), None);
        // get_full_content requires the full UUID — look it up via prefix first.
        let entry = db.get_by_uuid_prefix(&short).unwrap().expect("entry");
        let full = db.get_full_content(&entry.memory_uuid).unwrap().expect("content present");
        assert_eq!(full, "the full content payload here");
    }

    #[test]
    fn get_full_content_returns_none_for_unknown_uuid() {
        let (db, _dir) = fresh_db();
        // Pass a syntactically-plausible full UUID that doesn't exist.
        assert!(db.get_full_content("00000000-0000-0000-0000-000000000000").unwrap().is_none());
    }

    #[test]
    fn since_returns_memories_after_timestamp() {
        let (db, _dir) = fresh_db();
        db.keep_at_for_tests("before", "before", None, Some("2026-01-01 00:00:00"), Some(&MockBackend))
            .unwrap();
        db.keep_at_for_tests("after", "after", None, Some("2026-03-01 00:00:00"), Some(&MockBackend))
            .unwrap();
        let results = db.since("2026-02-01 00:00:00", 10).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].gist, "after");
    }

    #[test]
    fn random_returns_none_on_empty_db() {
        let (db, _dir) = fresh_db();
        assert!(db.random().unwrap().is_none());
    }

    #[test]
    fn random_returns_some_when_memories_exist() {
        let (db, _dir) = fresh_db();
        insert(&db, "only memory", None, None);
        let entry = db.random().unwrap().expect("entry");
        assert_eq!(entry.gist, "only memory");
    }

    #[test]
    fn embedding_model_round_trips() {
        let (db, _dir) = fresh_db();
        assert!(db.get_embedding_model().unwrap().is_none(), "no model set initially");
        db.set_embedding_model("test-model-id").unwrap();
        assert_eq!(db.get_embedding_model().unwrap().as_deref(), Some("test-model-id"));
    }

    #[test]
    fn unembedded_memories_is_empty_when_all_cached() {
        let (db, _dir) = fresh_db();
        // Inserts with MockBackend cache embeddings, so no uncached.
        insert(&db, "memory one", None, None);
        insert(&db, "memory two", None, None);
        let uncached = db.unembedded_memories().unwrap();
        assert_eq!(uncached.len(), 0);
    }

    /// Before 5.2.0 a vector of another size (Ollama's default model answers with
    /// 768 numbers) was stored, and every search skipped it. Such a vector counts
    /// as missing: the memory is counted as not yet embedded, found by its words
    /// meanwhile, and given a vector by backfill.
    #[test]
    fn a_stored_vector_of_the_wrong_size_counts_as_missing_until_backfill_makes_it_again() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("lunch at noon", "lunch", None, Some(&MockBackend)).unwrap();
        let old = db.keep_with_backend("the deploy key rotates monthly", "deploy key rotation", None, Some(&MockBackend)).unwrap().uuid;
        for table in ["memory_embeddings", "memory_gist_embeddings"] {
            db.conn().unwrap().execute(
                &format!("UPDATE {table} SET embedding = zeroblob(768 * 4) WHERE memory_uuid LIKE ?1"),
                [format!("{old}%")]).unwrap();
        }
        assert_eq!(db.unembedded_count().unwrap(), 1);
        assert_eq!(db.embedding_count().unwrap(), 1, "only the usable vector is counted");
        let hits = before_filling(&db, "deploy key");
        assert!(hits.iter().any(|h| h.memory_uuid.starts_with(&old)), "{:?}", hits.iter().map(|h| &h.gist).collect::<Vec<_>>());

        let mut backend = || -> Result<std::rc::Rc<dyn crate::embedding::EmbeddingBackend>, String> {
            Ok(std::rc::Rc::new(MockBackend))
        };
        assert_eq!(db.backfill(&mut backend).unwrap(), (1, 1, 0), "the body and the gist are made again");
        assert_eq!(db.unembedded_count().unwrap(), 0);
        assert_eq!(db.embedding_count().unwrap(), 2);
        assert!(db.ungisted_memories().unwrap().is_empty());
    }

    /// The nearest results come however far they are, and are said not to be close when
    /// none is: never of one that holds a name asked for, or that was found by its words.
    #[test]
    fn a_search_says_when_nothing_it_found_is_close() {
        /// Each text at an angle to the question that gives the score its number names.
        struct At;
        impl crate::embedding::EmbeddingBackend for At {
            fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
                let cos = if text.contains("near") { 0.45f32 } else if text.contains("between") { 0.33 } else if text.contains("far") { 0.2 } else if text.contains("away") { -0.1 } else { 1.0 };
                let mut v = vec![0.0; MOCK_DIM];
                (v[0], v[1]) = (cos, (1.0 - cos * cos).sqrt());
                Ok(v)
            }
            fn name(&self) -> &str { "at" }
        }
        let (db, _dir) = fresh_db();
        let far = |q: &str| db.search(q, &Window::all(), 5, Some(&At)).unwrap();
        assert!(!far("question").none_close, "nothing found is not something far");
        db.keep_with_backend("far", "far", None, Some(&At)).unwrap();
        db.keep_with_backend("away with Zorbex", "away", None, Some(&At)).unwrap();
        let found = far("question");
        assert!(found.none_close && found.entries.len() == 2, "the results stay");
        assert_eq!(Searched::none_close_line(&found.entries.iter().collect::<Vec<_>>()),
            "None of these is close to what was asked (the nearest scores 0.200).");
        assert!(!far("question about Zorbex").none_close, "one holds the name asked for");
        // One that waits for its vector holds a word of the question.
        db.keep_with_backend("the question itself", "waits", None, Some(&FailingBackend)).unwrap();
        let waiting = db.search_filling("question", &Window::all(), 5, Some(&At), std::time::Duration::ZERO).unwrap();
        assert!(waiting.entries.iter().any(|e| e.score.is_none()) && !waiting.none_close);
        db.keep_with_backend("near", "near", None, Some(&At)).unwrap();
        assert!(!far("something").none_close);
        // Between the two levels, it depends on how many there are to be nearest.
        let (few, _dir) = fresh_db();
        for n in 1..=4 {
            few.keep_with_backend("between", "between", None, Some(&At)).unwrap();
            assert_eq!(few.search("question", &Window::all(), 5, Some(&At)).unwrap().none_close, n >= 4, "{n} memories");
        }
        // Words alone give no score to judge by.
        assert!(!db.search("far", &Window::all(), 5, Some(&crate::embedding::NotHereYet)).unwrap().none_close);
    }

    /// Asked for `name`, embeds everything alike, `pause` a text, and counts them.
    struct Slow(&'static str, std::time::Duration, std::cell::Cell<usize>);
    impl crate::embedding::EmbeddingBackend for Slow {
        fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
            std::thread::sleep(self.1);
            self.2.set(self.2.get() + 1);
            let mut v = vec![0.0; MOCK_DIM];
            v[usize::from(text == "question")] = 1.0;
            Ok(v)
        }
        fn name(&self) -> &str { self.0 }
    }

    /// The level was measured with the built-in model, and says nothing of a service's
    /// scores. Nor is a service sent memories kept before it stood in.
    #[test]
    fn a_service_s_scores_are_not_judged_and_it_is_sent_no_earlier_memories() {
        for (name, judged) in [("builtin", true), ("ollama", false)] {
            let (db, _dir) = fresh_db();
            let be = Slow(name, std::time::Duration::ZERO, Default::default());
            db.keep_with_backend("far", "far", None, Some(&be)).unwrap();
            assert_eq!(db.search("question", &Window::all(), 5, Some(&be)).unwrap().none_close, judged, "{name}");
            db.keep_words("kept before", "before", None, &[]).unwrap();
            db.search("question", &Window::all(), 5, Some(&be)).unwrap();
            assert_eq!(db.unembedded_count().unwrap(), usize::from(!judged), "{name}");
        }
    }

    /// A folder a service has made a vector in says so, by whichever road the vector came,
    /// and its scores are no longer judged: the memory asked for can be the one that seems
    /// far. The other memories and the search go on as before.
    #[test]
    fn a_folder_with_a_service_s_vectors_has_no_scores_judged() {
        let zero = std::time::Duration::ZERO;
        let (own, service) = (Slow("builtin", zero, Default::default()), Slow("ollama", zero, Default::default()));
        let roads: [(&str, fn(&DatabaseManager, &Slow)); 3] = [
            ("a keep", |db, by| { db.keep_with_backend("one more", "more", None, Some(by)).unwrap(); }),
            ("a backfill", |db, _| {
                db.keep_words("one more", "more", None, &[]).unwrap();
                db.backfill(&mut || Ok(std::rc::Rc::new(Slow("ollama", std::time::Duration::ZERO, Default::default())))).unwrap();
            }),
            ("a gist made by a search", |db, by| {
                db.conn().unwrap().execute("DELETE FROM memory_gist_embeddings", []).unwrap();
                db.search("question", &Window::all(), 5, Some(by)).unwrap();
            }),
        ];
        for (road, by_a_service) in roads {
            let (db, _dir) = fresh_db();
            db.keep_with_backend("far", "far", None, Some(&own)).unwrap();
            let judged = || db.search("question", &Window::all(), 5, Some(&own)).unwrap();
            assert!(judged().none_close, "{road}: before");
            by_a_service(&db, &service);
            let found = judged();
            assert!(!found.none_close && !found.by_words && !found.entries.is_empty(), "{road}: after");
        }
    }

    /// While a text is embedded in a fill without a limit, nothing holds the folder's file
    /// open. SQLite keeps the log beside it for as long as something does.
    #[test]
    fn a_long_fill_doesn_t_hold_the_folder_open() {
        struct Looks(std::path::PathBuf, std::cell::RefCell<Vec<bool>>);
        impl crate::embedding::EmbeddingBackend for Looks {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> {
                self.1.borrow_mut().push(self.0.exists());
                Ok(vec![0.5; MOCK_DIM])
            }
            fn name(&self) -> &str { "looks" }
        }
        let (db, _dir) = fresh_db();
        for n in 0..3 { db.keep_words(&format!("memory {n}"), "m", None, &[]).unwrap(); }
        let log = std::path::PathBuf::from(format!("{}-wal", db.db_path));
        {
            let conn = db.conn().unwrap();
            conn.execute("UPDATE _meta SET value = value", []).unwrap();
            assert!(log.exists(), "the test tells by the log that a file is open");
        }
        let looks = Looks(log, Default::default());
        db.fill_in(&looks, std::time::Duration::MAX);
        assert_eq!(*looks.1.borrow(), [false; 6], "words and gists of three memories");
        assert_eq!(db.unembedded_count().unwrap(), 0);
    }

    /// Filling in stops when its time is up, and what is left waits for the next search.
    #[test]
    fn filling_in_keeps_to_its_time() {
        let (db, _dir) = fresh_db();
        for n in 0..30 { db.keep_words(&format!("memory {n}"), "m", None, &[]).unwrap(); }
        let be = Slow("slow", std::time::Duration::from_millis(50), Default::default());
        db.fill_in(&be, std::time::Duration::from_millis(120));
        let left = db.unembedded_count().unwrap();
        assert!(left > 0 && left < 30, "{left} left of 30");
        db.fill_in(&be, std::time::Duration::MAX);
        assert_eq!(db.unembedded_count().unwrap(), 0);
        assert!(db.ungisted_memories().unwrap().is_empty());
    }

    /// Beside a program that is writing, a search doesn't wait to store the vectors it
    /// makes on the way: it answers, and they are made another time.
    #[test]
    fn a_search_doesn_t_wait_for_a_writer_to_store_what_it_fills_in() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("lunch at noon", "lunch", None, Some(&MockBackend)).unwrap();
        db.conn().unwrap().execute("DELETE FROM memory_gist_embeddings", []).unwrap();
        db.keep_words("the harbor plan", "harbor", None, &[]).unwrap();
        let writer = db.conn().unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = std::time::Instant::now();
        let found = db.search("harbor", &Window::all(), 5, Some(&MockBackend)).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(15), "it waited {:?}", started.elapsed());
        assert_eq!(found.entries.len(), 2);
        assert_eq!(db.unembedded_count().unwrap(), 1);
        writer.execute_batch("ROLLBACK").unwrap();
        db.search("harbor", &Window::all(), 5, Some(&MockBackend)).unwrap();
        assert_eq!(db.unembedded_count().unwrap(), 0);
    }

    /// Given no model, a search loads one to fill in what waits, when something does.
    #[test]
    fn a_search_given_no_model_loads_one_to_fill_in() {
        thread_local!(static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
        crate::embedding::TESTS_BACKEND.set(Some(|| { MADE.set(MADE.get() + 1); Box::new(MockBackend) }));
        let (db, _dir) = fresh_db();
        db.keep_words("the harbor plan", "harbor", None, &[]).unwrap();
        let found = db.search("anything", &Window::all(), 5, None).unwrap();
        assert!(!found.by_words && MADE.get() == 1, "loaded {} times", MADE.get());
        assert_eq!(db.unembedded_count().unwrap(), 0);
        crate::embedding::TESTS_BACKEND.set(None);
    }

    /// A folder that can't be written to is searched as it is, and nothing is said to
    /// have failed.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_written_to_is_still_searched() {
        use std::os::unix::fs::PermissionsExt;
        let (db, dir) = fresh_db();
        db.keep_with_backend("lunch at noon", "lunch", None, Some(&MockBackend)).unwrap();
        db.keep_words("the harbor plan", "harbor", None, &[]).unwrap();
        db.conn().unwrap().execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let mode = |path: &Path, m: u32| std::fs::set_permissions(path, std::fs::Permissions::from_mode(m)).unwrap();
        // Something else keeps it open, as a window does, so its index is there to read.
        let open = db.conn().unwrap();
        let _: i64 = open.query_row("SELECT count(*) FROM memories", [], |r| r.get(0)).unwrap();
        mode(Path::new(&db.db_path), 0o400);
        mode(dir.path(), 0o500);
        let writable = std::fs::OpenOptions::new().write(true).open(&db.db_path).is_ok();
        let found = db.search("harbor", &Window::all(), 5, Some(&MockBackend));
        let left = db.unembedded_count();
        mode(dir.path(), 0o700);
        mode(Path::new(&db.db_path), 0o600);
        if writable { return; } // root
        let found = found.unwrap_or_else(|e| panic!("the search failed: {e}"));
        assert_eq!((found.entries.len(), left), (2, Ok(1)));
    }

    /// A vector of the wrong size is never stored, and the memory isn't said to have one.
    #[test]
    fn a_vector_of_the_wrong_size_is_never_stored() {
        struct Long;
        impl crate::embedding::EmbeddingBackend for Long {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Ok(vec![1.0; 768]) }
            fn name(&self) -> &str { "long" }
        }
        let (db, _dir) = fresh_db();
        let kept = db.keep_with_backend("the harbor plan", "harbor", None, Some(&Long)).unwrap();
        assert!(!kept.embedded && kept.why_not_embedded.as_deref().is_some_and(|w| w.contains("768")), "{:?}", kept.why_not_embedded);
        db.fill_in(&Long, std::time::Duration::MAX);
        db.search("harbor", &Window::all(), 5, Some(&MockBackend)).unwrap();
        db.conn().unwrap().execute("DELETE FROM memory_gist_embeddings", []).unwrap();
        db.gist_vectors(&Long, &Window::all(), GIST_FILL_BUDGET);
        let wrong: i64 = db.conn().unwrap().query_row("SELECT (SELECT count(*) FROM memory_embeddings WHERE length(embedding) <> 1536)
            + (SELECT count(*) FROM memory_gist_embeddings WHERE length(embedding) <> 1536)", [], |r| r.get(0)).unwrap();
        assert_eq!(wrong, 0);
    }

    /// The memory, its place in a thread and its image are in the file before the search
    /// model is asked for anything: whatever becomes of the model, the network or the
    /// program from then on, it is kept.
    #[test]
    fn a_memory_is_in_the_file_before_the_model_is_asked_for_anything() {
        struct Looks(String, std::cell::RefCell<Vec<(i64, i64)>>);
        impl Looks {
            fn look(&self) {
                let conn = Connection::open(&self.0).unwrap();
                let n = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
                self.1.borrow_mut().push((n("SELECT count(*) FROM memories"), n("SELECT count(*) FROM memory_images")));
            }
        }
        impl crate::embedding::EmbeddingBackend for Looks {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { self.look(); Ok(vec![0.0; MOCK_DIM]) }
            fn name(&self) -> &str { "looks" }
            fn embeds(&self) -> bool { self.look(); true }
        }
        let (db, _dir) = fresh_db();
        let looks = Looks(db.db_path.clone(), Default::default());
        let first = db.keep_with_backend("first", "first", None, Some(&looks)).unwrap();
        assert!(first.embedded && looks.1.borrow().iter().all(|seen| *seen == (1, 0)), "{:?}", looks.1.borrow());
        looks.1.borrow_mut().clear();
        db.keep_with_images("reply", "reply", Some(&first.uuid), &[Attach::New(picture(3))], Some(&looks)).unwrap();
        assert!(!looks.1.borrow().is_empty() && looks.1.borrow().iter().all(|seen| *seen == (2, 1)), "{:?}", looks.1.borrow());
    }

    /// A program that ends between the write and the vectors leaves a memory without
    /// any. The next search that has a model gives it both, and so does a backfill.
    #[test]
    fn a_memory_left_without_vectors_gets_them_from_a_search_or_a_backfill() {
        for by_search in [true, false] {
            let (db, _dir) = fresh_db();
            let kept = db.keep_words("the harbor plan", "harbor", None, &[]).unwrap();
            assert_eq!((kept.embedded, db.unembedded_count().unwrap()), (false, 1));
            // Without a model it is found by its words, and stays as it is.
            let found = db.search("harbor", &Window::all(), 5, Some(&crate::embedding::NotHereYet)).unwrap();
            assert!(found.by_words && found.entries.len() == 1 && db.unembedded_count().unwrap() == 1);
            if by_search {
                let found = db.search("anything else", &Window::all(), 5, Some(&MockBackend)).unwrap();
                assert!(!found.by_words && found.entries.len() == 1, "the search that fills it in finds it by meaning");
            } else {
                let mut backend = || -> Result<std::rc::Rc<dyn crate::embedding::EmbeddingBackend>, String> { Ok(std::rc::Rc::new(MockBackend)) };
                assert_eq!(db.backfill(&mut backend).unwrap(), (1, 1, 0));
            }
            assert_eq!(db.unembedded_count().unwrap(), 0);
            assert!(db.ungisted_memories().unwrap().is_empty());
        }
    }

    #[test]
    fn a_word_without_its_accents_is_typed_in_two_ways() {
        let both = |t: &str| without_accents(&fold(t));
        for (text, bare, double) in [
            ("Mülltonnen", "mulltonnen", "muelltonnen"), ("Größe", "grosse", "groesse"), ("Rødgrød", "rodgrod", "roedgroed"),
            ("Skärgårdsbåten", "skargardsbaten", "skaergaardsbaaten"), ("Færgen", "faergen", "faergen"), ("cœur", "coeur", "coeur"),
            ("Łóżko źle", "lozko zle", "lozko zle"), ("piñón", "pinon", "pinon"), ("Đà Nẵng", "da nang", "da nang"),
            ("e\u{301}lan", "elan", "elan"), ("Οδός", "οδοσ", "οδοσ"), ("Ёлка", "елка", "елка"), ("plain text", "plain text", "plain text"),
        ] {
            assert_eq!(both(text), (bare.to_string(), double.to_string()), "{text}");
        }
        // Another letter, not the same one with something left out.
        for text in ["йод", "が", "한국", "हिंदी", "עִבְרִית", "東京"] {
            assert_eq!(both(text).0, fold(text), "{text}");
        }
    }

    /// With every text equally far in meaning, the words alone decide.
    #[test]
    fn a_word_is_found_with_or_without_its_accents_and_as_typed_first() {
        let (db, _dir) = fresh_db();
        for (gist, text) in [("bins", "Mülltonnen am Dienstag"), ("key", "Schluessel beim Nachbarn"), ("nice", "ein schöner Abend, schön war es"),
                             ("already", "schon wieder Regen"), ("mac", "le the\u{301}a\u{302}tre municipal"), ("rest", "Lampe gekauft")] {
            db.keep_with_backend(text, gist, None, Some(&MockBackend)).unwrap();
        }
        let first = |q: &str| db.semantic_search_with(q, &Window::all(), 6, Some(&MockBackend)).unwrap()[0].gist.clone();
        for (q, gist) in [("Mülltonnen", "bins"), ("Muelltonnen", "bins"), ("mulltonnen", "bins"), ("Schlüssel", "key"),
                          ("theatre", "mac"), ("théâtre", "mac"), ("schön", "nice"), ("schon", "already")] {
            assert_eq!(first(q), gist, "{q}");
        }
        // The one with other accents still comes before what has nothing of it.
        let both = db.semantic_search_with("schon", &Window::all(), 6, Some(&MockBackend)).unwrap();
        assert_eq!(both[1].gist, "nice");
        assert!(both[0].score > both[1].score && both[1].score > both[2].score);
        // By words alone, too: as typed where there is one, and otherwise without accents.
        let words = |q: &str| db.keyword_search(q, 6).unwrap().into_iter().map(|e| e.gist).collect::<Vec<_>>();
        assert_eq!(words("muelltonnen"), ["bins"]);
        assert_eq!(words("Mulltonnen"), ["bins"]);
        assert_eq!(words("schon"), ["already", "nice"]);
        assert!(words("nirgends").is_empty());
        // --grep promises the word as it was typed.
        let grep = |t: &str| db.grep_in(&crate::dig::Terms::parse(&[t]).unwrap(), &Window::all(), None, 9).unwrap().lines;
        assert_eq!((grep("Mülltonnen"), grep("Mulltonnen")), (1, 0));
    }

    /// Words a letter apart are two words. Guessing that one was a slip for the other brought
    /// up the house for the horse, and on 1,474 recorded questions gained nothing (27 Dec 2026).
    #[test]
    fn a_word_is_not_taken_for_one_that_is_like_it() {
        let (db, _dir) = fresh_db();
        for (gist, text) in [("teeth", "the dentist moved to Tuesday"), ("bins", "die Mülltonnen stehen draußen"), ("farm", "the horse needs new shoes"), ("lamp", "a lamp for the hallway")] {
            db.keep_with_backend(text, gist, None, Some(&MockBackend)).unwrap();
        }
        let held = |q: &str| db.word_cover(q, &Window::all(), &Spelt::default()).unwrap().0.len();
        for q in ["dentist", "mulltonnen", "muelltonnen", "horse"] { assert_eq!(held(q), 1, "{q}"); }
        for q in ["house", "dentsit", "Mulltonen", "horses"] { assert_eq!(held(q), 0, "{q}"); }
    }

    /// Every text the same distance from every question, so only the words tell.
    struct Even;
    impl crate::embedding::EmbeddingBackend for Even {
        fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
            let mut v = vec![0.0; MOCK_DIM];
            if text.starts_with("? ") { v[0] = 1.0 } else { (v[0], v[1]) = (0.2, 0.96f32.sqrt()) }
            Ok(v)
        }
        fn name(&self) -> &str { "even" }
    }

    #[test]
    fn a_short_note_that_answers_is_not_said_to_be_far() {
        /// "gym at 7" for "exercise", as the built-in model has them.
        struct Gym;
        impl crate::embedding::EmbeddingBackend for Gym {
            fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
                let cos = if text == "gym at 7" { 0.52f32 } else if text == "exercise" { 1.0 } else { 0.1 };
                let mut v = vec![0.0; MOCK_DIM];
                (v[0], v[1]) = (cos, (1.0 - cos * cos).sqrt());
                Ok(v)
            }
            fn name(&self) -> &str { "gym" }
        }
        let (db, _dir) = fresh_db();
        for t in ["gym at 7", "rent is due on Friday", "call the bank tomorrow", "the car needs new tyres", "books to take back"] {
            db.keep_with_backend(t, t, None, Some(&Gym)).unwrap();
        }
        let found = db.search("exercise", &Window::all(), 5, Some(&Gym)).unwrap();
        assert_eq!(found.entries[0].gist, "gym at 7");
        assert!((found.entries[0].score.unwrap() - 0.52).abs() < 1e-4 && !found.none_close, "nothing is taken off where nothing holds the word");
        // By its gist alone, too, and when others stand before it on a short page.
        let (db, _dir) = fresh_db();
        for i in 0..5 { let t = format!("something else entirely {i}"); db.keep_with_backend(&t, &t, None, Some(&Gym)).unwrap(); }
        db.keep_with_backend("a long body about something else", "gym at 7", None, Some(&Gym)).unwrap();
        assert!(!db.search("exercise", &Window::all(), 5, Some(&Gym)).unwrap().none_close);
    }

    /// Lower in the list is not far: what a short note loses for standing in the way of
    /// another doesn't count when it is asked whether anything is close, on the page or
    /// below it.
    #[test]
    fn a_short_note_put_lower_still_counts_as_near() {
        struct Page;
        impl crate::embedding::EmbeddingBackend for Page {
            fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
                let cos = if text == "oil change" { 0.4f32 } else if text == "schon" { 1.0 } else { 0.0 };
                let mut v = vec![0.0; MOCK_DIM];
                (v[0], v[1]) = (cos, (1.0 - cos * cos).sqrt());
                Ok(v)
            }
            fn name(&self) -> &str { "page" }
        }
        let (db, _dir) = fresh_db();
        for t in ["ein schöner Abend war schön", "a longer note", "another longer note", "one more longer note"] { db.keep_with_backend(t, t, None, Some(&Page)).unwrap(); }
        // Held as typed in another folder, so what is held here counts for half.
        let known = Spelt { typed: ["schon".to_string()].into(), ..Spelt::default() };
        let search = |limit| db.search_knowing("schon", &Window::all(), limit, Some(&Page), None, &known).unwrap();
        assert!(search(5).none_close, "0.25 is far");
        db.keep_with_backend("oil change", "oil change", None, Some(&Page)).unwrap();
        let found = search(5);
        assert_eq!(found.entries[1].gist, "oil change");
        assert!((found.entries[1].score.unwrap() - 0.249).abs() < 1e-4 && !found.none_close);
        assert!(search(1).entries[0].gist.starts_with("ein") && !search(1).none_close, "below the page");
    }

    #[test]
    fn a_word_as_typed_is_not_made_common_by_its_like() {
        let (db, _dir) = fresh_db();
        for i in 0..3 { for w in ["fordern", "fördern"] { let t = format!("wir {w} es {i}"); db.keep_with_backend(&t, &t, None, Some(&Even)).unwrap(); } }
        for i in 0..4 { let t = format!("Lampe Nummer {i}"); db.keep_with_backend(&t, &t, None, Some(&Even)).unwrap(); }
        for w in ["fordern", "fördern"] {
            let found = db.search(&format!("? {w}"), &Window::all(), 10, Some(&Even)).unwrap();
            assert!(found.entries[..3].iter().all(|e| e.gist.contains(w) && (e.score.unwrap() - 0.6).abs() < 1e-4), "{w}");
            assert!((found.entries[3].score.unwrap() - 0.4).abs() < 1e-4 && !found.entries[3].gist.contains("Lampe"), "{w}: its like comes next");
        }
        // Held in one memory both ways, it is held as typed.
        db.keep_with_backend("schön und schon", "both", None, Some(&Even)).unwrap();
        let (cover, spelt) = db.word_cover("schon", &Window::all(), &Spelt::default()).unwrap();
        assert_eq!(cover.into_values().collect::<Vec<_>>(), [1.0]);
        assert!(spelt.typed.contains("schon") && spelt.other_accents.is_empty());
    }

    #[test]
    fn words_alone_find_each_word_with_other_accents_where_nothing_holds_it_as_typed() {
        let (db, _dir) = fresh_db();
        for (t, g) in [("wann kommt der Zug", "train"), ("die Mülltonnen stehen draußen", "bins"), ("schon spät", "late"), ("schöner Tag", "day")] {
            db.keep_with_backend(t, g, None, Some(&MockBackend)).unwrap();
        }
        let found = |q: &str| { let mut g: Vec<String> = db.keyword_search(q, 9).unwrap().into_iter().map(|e| e.gist).collect(); g.sort(); g };
        assert_eq!(found("wann Mulltonnen"), ["bins", "train"]);
        assert_eq!(found("\u{301}"), Vec::<String>::new(), "a lone accent is held by nothing");
        assert_eq!(db.keyword_search("schon", 9).unwrap().into_iter().map(|e| e.gist).collect::<Vec<_>>(), ["late", "day"], "as typed first, whichever is newer");
        // One that waits for its vector is found so too, in a folder that has some.
        db.keep_with_backend("der Schlüssel liegt im Büro", "key", None, Some(&FailingBackend)).unwrap();
        for q in ["Schlüssel", "schluessel", "schlussel"] {
            let hits = db.search_filling(q, &Window::all(), 9, Some(&MockBackend), std::time::Duration::ZERO).unwrap().entries;
            assert!(hits.iter().any(|e| e.gist == "key" && e.score.is_none()), "{q}");
        }
    }

    /// "à" without its accent is a letter nearly every memory has, and "für" is in "further":
    /// newer notes with those pushed the one that was asked for off the page.
    #[test]
    fn a_short_word_without_its_accents_finds_only_itself() {
        let (db, _dir) = fresh_db();
        db.keep_words("Hotel in Paris booked for May.", "Paris trip", None, &[]).unwrap();
        db.keep_words("ein Kuchen fur Anna", "cake", None, &[]).unwrap();
        for i in 0..30 { db.keep_words(&format!("Standup {i}, no further news, calm"), "standup", None, &[]).unwrap(); }
        let found = |q: &str| db.keyword_search(q, 5).unwrap().into_iter().map(|e| e.gist).collect::<Vec<_>>();
        assert_eq!(found("voyage à Paris"), ["Paris trip"]);
        assert_eq!(found("für"), ["cake"]);
        assert!(found("è").is_empty());
    }

    #[test]
    fn a_page_found_by_words_is_the_newest_that_hold_them_and_no_longer_than_asked() {
        let (db, _dir) = fresh_db();
        for (t, g) in [("schon spät", "typed 1"), ("Mülltonnen raus", "other 1"), ("schon wieder", "typed 2"), ("Mülltonnen rein", "other 2"), ("schon gut", "typed 3")] {
            db.keep_with_backend(t, g, None, Some(&MockBackend)).unwrap();
        }
        let found = |q: &str, n: usize| db.keyword_search(q, n).unwrap().into_iter().map(|e| e.gist).collect::<Vec<_>>();
        assert_eq!(found("schon", 2), ["typed 3", "typed 2"]);
        assert_eq!(found("schon nirgends", 2), ["typed 3", "typed 2"], "a word nothing holds makes the page no longer");
        // What is found with other accents doesn't fill the page before a later memory shows
        // that the word is held as typed after all.
        db.keep_with_backend("Mülltonnen, noch mehr", "other 3", None, Some(&MockBackend)).unwrap();
        assert_eq!(found("mulltonnen", 2), ["other 3", "other 2"]);
        db.conn().unwrap().execute("INSERT INTO memories (memory_uuid, payload, created_at) VALUES (?1, ?2, '2001-01-01 00:00:00')",
            ["a".repeat(36), r#"{"gist":"as typed","content":"Mulltonnen so geschrieben"}"#.to_string()]).unwrap();
        db.conn().unwrap().execute("INSERT INTO memories (memory_uuid, payload, created_at) VALUES (?1, ?2, '2000-01-01 00:00:00')",
            ["b".repeat(36), r#"{"gist":"typed before","content":"Mulltonnen"}"#.to_string()]).unwrap();
        assert_eq!(found("mulltonnen", 2), ["as typed", "typed before"]);
        assert_eq!(found("mulltonnen schon", 1), ["typed 3"]);
        let known = Spelt { typed: ["mulltonnen".to_string()].into(), ..Spelt::default() };
        let (fresh, _dir) = fresh_db();
        fresh.keep_with_backend("Mülltonnen raus", "bins", None, Some(&MockBackend)).unwrap();
        assert!(fresh.keyword_search_knowing("mulltonnen", &Window::all(), 5, &known).unwrap().entries.is_empty());
    }

    #[test]
    fn a_waiting_memory_is_not_guessed_at_when_the_word_is_held_as_typed() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("schöne Grüße", "waits", None, Some(&FailingBackend)).unwrap();
        db.keep_with_backend("eine Lampe", "lamp", None, Some(&MockBackend)).unwrap();
        let waits = |known: &Spelt| db.search_knowing("schone", &Window::all(), 5, Some(&MockBackend), None, known).unwrap()
            .entries.iter().any(|e| e.gist == "waits");
        assert!(waits(&Spelt::default()));
        assert!(!waits(&Spelt { typed: ["schone".to_string()].into(), ..Spelt::default() }), "another folder holds it");
        db.keep_with_backend("ich schone mich", "rest", None, Some(&MockBackend)).unwrap();
        assert!(!waits(&Spelt::default()), "this folder holds it");
    }

    /// A search of many folders comes to the last of them with no time left for bodies.
    /// Their gists are still made, or the same folders would go without for good; asked
    /// again for the spelling, a folder makes nothing more.
    #[test]
    fn a_folder_reached_late_still_gets_its_gists_and_one_asked_again_does_not() {
        for (fill, left) in [(Some(std::time::Duration::ZERO), 0), (None, 1)] {
            let (db, _dir) = fresh_db();
            db.keep_with_backend("the bins go out on Tuesday", "bins", None, Some(&MockBackend)).unwrap();
            db.conn().unwrap().execute("DELETE FROM memory_gist_embeddings", []).unwrap();
            assert_eq!(db.ungisted_memories().unwrap().len(), 1);
            db.search_knowing("bins", &Window::all(), 5, Some(&MockBackend), fill, &Spelt::default()).unwrap();
            assert_eq!(db.ungisted_memories().unwrap().len(), left);
        }
    }

    #[test]
    fn folders_that_took_a_word_for_another_are_asked_again_and_never_for_less() {
        let spelt = |typed: &[&str], other: &[&str]| {
            let set = |w: &[&str]| w.iter().map(|w| w.to_string()).collect();
            Spelt { typed: set(typed), other_accents: set(other) }
        };
        let run = |spelt: Vec<Spelt>, by_words: bool| {
            let mut found: Vec<(usize, Searched)> = spelt.into_iter().enumerate().map(|(i, spelt)| (i, Searched { spelt, ..Searched::default() })).collect();
            let asked = std::cell::RefCell::new(Vec::new());
            spelt_alike(&mut found, |&i, _| { asked.borrow_mut().push(i); Ok(Searched { none_close: true, by_words, ..Searched::default() }) });
            (asked.into_inner(), found.iter().map(|(_, s)| s.none_close).collect::<Vec<_>>())
        };
        assert_eq!(run(vec![spelt(&["schon"], &[]), spelt(&[], &["schon"]), spelt(&[], &[])], false), (vec![1], vec![false, true, false]));
        assert_eq!(run(vec![spelt(&[], &["schon"]), spelt(&["schon"], &[])], false).0, [0]);
        assert!(run(vec![spelt(&[], &["a"]), spelt(&[], &["a"])], false).0.is_empty(), "nobody holds it as typed");
        assert_eq!(run(vec![spelt(&["schon"], &[]), spelt(&[], &["schon"])], true).1, [false, false], "one by meaning is not given up for words");
    }

    #[test]
    fn a_whole_page_is_a_question_too() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("the bins go out", "bins", None, Some(&MockBackend)).unwrap();
        let page: String = (0..40_000).map(|i| format!("wörd{i} ")).collect();
        assert!(db.keyword_search(&page, 9).unwrap().is_empty());
        assert_eq!(db.keyword_search(&(page + "bins"), 9).unwrap().len(), 1);
    }

    #[test]
    fn a_short_text_is_measured_as_it_was_embedded_and_no_record_ends_the_search() {
        let (db, _dir) = fresh_db();
        let conn = db.conn().unwrap();
        for (id, payload) in [("a", r#"{"gist":"","event":"deployed the new site to production"}"#), ("b", "not a record at all"), ("c", r#"{"gist":"milk","content":""}"#),
                              ("d", "{}"), ("e", r#"{"gist":"lone \ud800 half","content":"dentist on Tuesday \ud83d"}"#), ("f", r#"{"content":"\n  oké \t"}"#), ("g", "[1]"), ("h", "null")] {
            let id = &format!("{id}{}", "0".repeat(35));
            conn.execute("INSERT INTO memories (memory_uuid, payload, created_at) VALUES (?1, ?2, '2026-12-01T00:00:00Z')", [id.as_str(), payload]).unwrap();
            store_vector(&conn, WORDS, id, &crate::embedding::EmbeddingBackend::embed(&Even, id).unwrap(), "even").unwrap();
        }
        let bytes: std::collections::HashMap<String, usize> = db.get_cached_embeddings().unwrap().into_iter().map(|c| (c.memory_uuid[..1].to_string(), c.bytes)).collect();
        assert_eq!((bytes["a"], bytes["b"], bytes["c"], bytes["d"], bytes["f"]), (57, 19, 4, 2, 4));
        assert_eq!(db.search("? dentist", &Window::all(), 20, Some(&Even)).unwrap().entries[0].memory_uuid[..1], *"e");
        assert_eq!(db.keyword_search("dentist", 9).unwrap().len(), 1);
        for q in ["? call Tuesday", "? \"dentist\"", "? call Müller"] { db.search(q, &Window::all(), 20, Some(&Even)).unwrap(); }
        assert_eq!(db.recent_in(&Window::all(), 20).unwrap().len(), 8);
        assert_eq!(db.newest_with_words(20, None, None, 99).unwrap().len(), 8);
        let grep = |t: &str| db.grep_in(&crate::dig::Terms::parse(&[t]).unwrap(), &Window::all(), None, 9).unwrap().lines;
        assert_eq!((grep("Tuesday"), grep("lone"), grep("None")), (1, 1, 0));
        assert!(db.ungisted_memories().is_ok() && db.newest_with_words(20, None, None, 9).unwrap().iter().any(|e| e.content.is_none()));
    }

    /// A note of a word lies near every question of a word. It must not come before the one
    /// that holds the word, and steps back for nothing else.
    #[test]
    fn a_note_of_a_word_steps_back_only_for_one_that_holds_the_word_asked() {
        /// The short texts are far nearer to any question than the others are.
        struct Hub;
        impl crate::embedding::EmbeddingBackend for Hub {
            fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
                let cos = match text.trim() { "ok" | "買う牛乳" | "11 letters." | "exactly 11." | "exactly 12.." => 0.9f32, "far" => -0.5, t if t.contains("dentist on") => 0.5, t if t.contains("body") => 0.1, _ => 1.0 };
                let mut v = vec![0.0; MOCK_DIM];
                (v[0], v[1]) = (cos, (1.0 - cos * cos).sqrt());
                Ok(v)
            }
            fn name(&self) -> &str { "hub" }
        }
        let (db, _dir) = fresh_db();
        let keep = |text: &str, gist: &str| { db.keep_with_backend(text, gist, None, Some(&Hub)).unwrap(); };
        let found = |q: &str| db.search(q, &Window::all(), 20, Some(&Hub)).unwrap().entries;
        let score = |q: &str, gist: &str| found(q).into_iter().find(|e| e.gist == gist).unwrap().score.unwrap();
        let about = |x: f32, y: f32| assert!((x - y).abs() < 1e-4, "{x} is not {y}");
        keep("  ok\n", "ok");
        keep("far", "far");
        keep("the dentist on Tuesday", "the dentist on Tuesday");
        for q in ["dentist", "Dentist?"] {
            assert_eq!(found(q)[0].gist, "the dentist on Tuesday", "{q}");
            about(score(q, "ok"), 0.749);
        }
        about(score("dentist", "far"), -0.5);
        // Behind the one that holds the word, and still before those that don't.
        keep("a body with nothing of it", "body");
        assert_eq!(found("dentist").iter().map(|e| e.gist.as_str()).collect::<Vec<_>>()[..3], ["the dentist on Tuesday", "ok", "body"]);
        // The one that holds the word itself stays where it is, before a nearer one that doesn't.
        assert_eq!(found("ok")[0].gist, "ok");
        about(score("ok?", "ok"), 0.95);
        // One word is one as they are compared, not as they are spaced.
        about(score("the_dentist", "ok"), 0.9);
        // Where nothing holds the word, or more is asked, the short one may be the answer.
        for q in ["teeth", "when is the dentist appointment"] { about(score(q, "ok"), 0.9); }
        // Short is the whole memory, not its title, nor a line under a longer title.
        keep("a body that says a good deal more", "11 letters.");
        about(score("dentist", "11 letters."), 0.9);
        keep("ok", "a title that says more than its body");
        about(score("dentist", "a title that says more than its body"), 0.9);
        keep("exactly 11.", "exactly 11.");
        about(score("dentist", "exactly 11."), 0.749);
        // Twelve bytes are enough, however few characters.
        for t in ["買う牛乳", "exactly 12.."] { keep(t, t); about(score("dentist", t), 0.9); }
    }

    /// A vector another program stored as text, even of the right length, is one search
    /// can't read: it counts as missing too, and the rest of the folder is still
    /// searched by meaning.
    #[test]
    fn a_vector_stored_as_text_counts_as_missing_and_stops_no_search() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("lunch at noon", "lunch", None, Some(&MockBackend)).unwrap();
        let old = db.keep_with_backend("the deploy key rotates monthly", "deploy key rotation", None, Some(&MockBackend)).unwrap().uuid;
        for table in ["memory_embeddings", "memory_gist_embeddings"] {
            db.conn().unwrap().execute(
                &format!("UPDATE {table} SET embedding = ?2 WHERE memory_uuid LIKE ?1"),
                [format!("{old}%"), "x".repeat(VECTOR_BYTES)]).unwrap();
        }
        assert_eq!((db.unembedded_count().unwrap(), db.embedding_count().unwrap()), (1, 1));
        let facts = db.facts().unwrap();
        assert_eq!((facts.by_meaning, facts.gists), (Some(1), Some(1)));
        let hits = before_filling(&db, "deploy key");
        assert!(hits.iter().any(|h| h.memory_uuid.starts_with(&old)), "not found by its words");
        assert!(hits.iter().any(|h| h.score.is_some()), "the other was not found by its meaning");

        let mut backend = || -> Result<std::rc::Rc<dyn crate::embedding::EmbeddingBackend>, String> {
            Ok(std::rc::Rc::new(MockBackend))
        };
        assert_eq!(db.backfill(&mut backend).unwrap(), (1, 1, 0));
        assert_eq!(db.unembedded_count().unwrap(), 0);
    }

    /// A long body about many things, and a gist that says what the memory is.
    /// Embeds a text by whether it says "pricing".
    struct PricingAxis;
    impl crate::embedding::EmbeddingBackend for PricingAxis {
        fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
            let mut v = vec![0.0; MOCK_DIM];
            if text.contains("pricing") { v[1] = 1.0 } else { v[0] = 1.0 }
            Ok(v)
        }
        fn name(&self) -> &str { "pricing-axis" }
    }

    #[test]
    fn a_memory_is_found_by_its_gist_when_its_body_says_something_else() {
        let (db, _dir) = fresh_db();
        for i in 0..12 {
            db.keep_with_backend(&format!("minutes of meeting {i}"), &format!("minutes {i}"), None, Some(&PricingAxis)).unwrap();
        }
        // The gist is stored with underscores; the model is given spaces.
        let it = db.keep_with_backend("long notes that wander through many subjects", "decision: annual_pricing",
            None, Some(&PricingAxis)).unwrap().uuid;
        struct Asks;
        impl crate::embedding::EmbeddingBackend for Asks {
            fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
                // The query is about pricing though it shares no word with the gist.
                if text == "what we charge" { let mut v = vec![0.0; MOCK_DIM]; v[1] = 1.0; return Ok(v); }
                PricingAxis.embed(text)
            }
            fn name(&self) -> &str { "asks" }
        }
        let hits = db.semantic_search_with("what we charge", &Window::all(), 3, Some(&Asks)).unwrap();
        assert!(hits[0].memory_uuid.starts_with(&it), "{:?}", hits.iter().map(|h| &h.gist).collect::<Vec<_>>());
    }

    #[test]
    fn an_older_memory_gains_its_gist_vector_when_the_folder_is_searched() {
        let (db, _dir) = fresh_db();
        let it = db.keep_with_backend("body", "decision: annual_pricing", None, Some(&PricingAxis)).unwrap().uuid;
        // As a folder from before 5.1.6: body vectors only.
        db.conn().unwrap().execute("DELETE FROM memory_gist_embeddings", []).unwrap();
        assert_eq!(db.ungisted_memories().unwrap().len(), 1);
        db.semantic_search_with("anything", &Window::all(), 3, Some(&PricingAxis)).unwrap();
        assert!(db.ungisted_memories().unwrap().is_empty());
        let n: i64 = db.conn().unwrap().query_row(
            "SELECT count(*) FROM memory_gist_embeddings WHERE memory_uuid LIKE ?1", [format!("{it}%")], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn words_split_at_underscores_and_rare_words_count_for_more() {
        assert_eq!(words_of("belief_loop_attack: A survived"), ["belief", "loop", "attack", "survived"]);
        let (db, _dir) = fresh_db();
        for i in 0..20 {
            db.keep_with_backend(&format!("the weekly report {i}"), &format!("report {i}"), None, Some(&MockBackend)).unwrap();
        }
        let rare = db.keep_with_backend("the tailscale login expired", "ops", None, Some(&MockBackend)).unwrap().uuid;
        // "the" and "report" are in more than half the folder and say nothing;
        // "about" is in no memory, so holding "tailscale" is not holding everything.
        let hits = db.word_cover("the report about tailscale", &Window::all(), &Spelt::default()).unwrap().0;
        assert_eq!(hits.len(), 1);
        let (id, held) = hits.iter().next().unwrap();
        assert!(id.starts_with(&rare));
        assert!(*held > 0.0 && *held < 1.0, "{held}");
        assert_eq!(db.word_cover("tailscale", &Window::all(), &Spelt::default()).unwrap().0.values().next().copied(), Some(1.0));
        assert!(db.word_cover("zebra", &Window::all(), &Spelt::default()).unwrap().0.is_empty());
        // In whichever capitals, as word search has it.
        db.keep_with_backend("the road is closed", "Hauptstraße", None, Some(&MockBackend)).unwrap();
        assert_eq!(db.word_cover("HAUPTSTRASSE", &Window::all(), &Spelt::default()).unwrap().0.len(), 1);
    }

    #[test]
    fn an_empty_folder_is_searched_without_a_hint_to_backfill() {
        let (db, _dir) = fresh_db();
        assert!(db.semantic_search_with("anything", &Window::all(), 5, Some(&MockBackend)).unwrap().is_empty());
        // The hint itself goes to stderr, so its choice is checked where it is made.
        assert_eq!(backfill_hint(db.count().unwrap(), || false), None, "an empty folder has nothing to backfill");
        assert_eq!(backfill_hint(1, || false), Some("Nothing here is embedded yet, so this goes by words. Later searches embed it, or 'geniuz backfill' now."));
        assert_eq!(backfill_hint(1, || true), None, "a backfill is not advised where the engine can't run");
    }

    #[test]
    fn backfill_makes_what_is_missing_and_loads_no_model_when_nothing_is() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("kept while the model was down", "outage", None, Some(&FailingBackend)).unwrap();
        db.keep_with_backend("kept before gists had vectors", "older", None, Some(&MockBackend)).unwrap();
        db.conn().unwrap().execute("DELETE FROM memory_gist_embeddings", []).unwrap();
        let loads = std::cell::Cell::new(0);
        let mut backend = || -> Result<std::rc::Rc<dyn crate::embedding::EmbeddingBackend>, String> {
            loads.set(loads.get() + 1);
            Ok(std::rc::Rc::new(MockBackend))
        };
        assert_eq!(db.backfill(&mut backend).unwrap(), (1, 2, 0));
        assert_eq!(db.unembedded_count().unwrap(), 0);
        let before = loads.get();
        assert!(before >= 1);
        assert_eq!(db.backfill(&mut backend).unwrap(), (0, 0, 0));
        assert_eq!(loads.get(), before, "a complete folder asks for no model");
    }

    /// A model that loads and refuses every text: each is counted, and the first reason kept.
    #[test]
    fn backfill_keeps_the_reason_the_first_failure_gave() {
        let (db, _dir) = fresh_db();
        db.keep_with_backend("kept while the model was down", "outage", None, Some(&FailingBackend)).unwrap();
        let mut backend = || -> Result<std::rc::Rc<dyn crate::embedding::EmbeddingBackend>, String> {
            Ok(std::rc::Rc::new(FailingBackend))
        };
        assert_eq!(
            db.backfill_with_reason(&mut backend).unwrap(),
            (0, 0, 1, Some("embedding backend unavailable".to_string()))
        );
    }
}
