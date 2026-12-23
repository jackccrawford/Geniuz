//! Exact match, line by line: `--grep` (search feature 2).
//!
//! Semantic search is for discovery; exact search is for recall — who, when,
//! did it happen, by proper name. A name is not a meaning: "Cubic" embeds near
//! "review", not near itself, and the deciding facts often sit deep in a body
//! a gist never mentions. So `--grep` reads FULL content and returns the
//! matching LINES, not whole memories, which keeps the reader's context small
//! (Ember's dig).
//!
//! A memory qualifies when EVERY term appears in it, anywhere; from it, each
//! line holding ANY term is shown. Matching is case-blind, Unicode included.

/// Lines longer than this are cut around their first match.
const LINE_MAX: usize = 240;

/// The terms of one `--grep` (each flag is one term; a term may hold spaces).
#[derive(Debug, Clone, PartialEq)]
pub struct Terms {
    raw: Vec<String>,
    lower: Vec<String>,
}

impl Terms {
    pub fn parse<S: AsRef<str>>(raw: &[S]) -> Result<Self, String> {
        let raw: Vec<String> = raw.iter().map(|t| t.as_ref().trim().to_string()).filter(|t| !t.is_empty()).collect();
        if raw.is_empty() {
            return Err("--grep needs a term to look for".to_string());
        }
        let lower = raw.iter().map(|t| t.to_lowercase()).collect();
        Ok(Terms { raw, lower })
    }

    /// Every term appears somewhere in `text`.
    pub fn all_in(&self, text: &str) -> bool {
        let t = text.to_lowercase();
        self.lower.iter().all(|term| t.contains(term.as_str()))
    }

    /// The lines of `text` holding any term, trimmed and cut to [`LINE_MAX`]
    /// around the first match.
    pub fn matching_lines(&self, text: &str) -> Vec<String> {
        text.lines()
            .filter_map(|line| {
                // Trimmed first, so the match is found in the text that is cut.
                let line = line.trim();
                let l = line.to_lowercase();
                let at = self.lower.iter().filter_map(|term| l.find(term.as_str())).min()?;
                Some(clip(line, at))
            })
            .collect()
    }

    /// A SQL prefilter on `expr`, numbered from `?first`: one case-blind
    /// `LIKE` per ASCII term. Terms with non-ASCII letters are left to
    /// [`Terms::all_in`], because SQLite folds only ASCII case and a `LIKE`
    /// on them could drop a true match. `("1", [])` when nothing narrows.
    pub fn sql(&self, expr: &str, first: usize) -> (String, Vec<String>) {
        let mut parts = Vec::new();
        let mut params = Vec::new();
        for term in self.raw.iter().filter(|t| t.is_ascii()) {
            parts.push(format!("{expr} LIKE ?{} ESCAPE '\\'", first + params.len()));
            params.push(format!("%{}%", escape_like(term)));
        }
        if parts.is_empty() {
            ("1".to_string(), params)
        } else {
            (parts.join(" AND "), params)
        }
    }

    /// How the search reads in a scope line: `grep "Cubic" "PR"`.
    pub fn describe(&self) -> String {
        let quoted: Vec<String> = self.raw.iter().map(|t| format!("\"{t}\"")).collect();
        format!("grep {}", quoted.join(" "))
    }
}

/// Terms as a person types them in one box: words, with "quoted phrases"
/// kept whole. `Cubic "pull request"` is two terms.
pub fn split_terms(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, part) in input.split('"').enumerate() {
        if i % 2 == 1 {
            if !part.trim().is_empty() {
                out.push(part.trim().to_string());
            }
        } else {
            out.extend(part.split_whitespace().map(String::from));
        }
    }
    out
}

/// The proper names in a meaning query (search feature 3): every "quoted
/// term", and every word that starts with a capital letter but is not the
/// query's first word. A deliberately simple rule, so it can be steered:
/// quote a term to make it a name; lowercase a word to make it a meaning.
/// "I" is always written with a capital, so it is no name unless it is quoted.
/// Plain lowercase queries have no names and rank exactly as before.
pub fn names(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = String::new();
    let mut quoted = query.split('"');
    if let Some(first) = quoted.next() {
        rest.push_str(first);
    }
    for (i, part) in quoted.enumerate() {
        if i % 2 == 0 {
            let p = part.trim();
            if !p.is_empty() {
                out.push(p.to_string());
            }
            rest.push(' ');
        } else {
            rest.push_str(part);
        }
    }
    let first_word = query.split_whitespace().next().unwrap_or("").trim_matches(|c: char| !c.is_alphanumeric());
    for (i, word) in rest.split_whitespace().enumerate() {
        let w = word.trim_matches(|c: char| !c.is_alphanumeric());
        let capital = w.chars().next().is_some_and(|c| c.is_uppercase());
        let is_first = i == 0 && w == first_word && !query.trim_start().starts_with('"');
        if capital && !is_first && !is_i(w) && !out.iter().any(|n| n == w) {
            out.push(w.to_string());
        }
    }
    out
}

/// "I", alone or joined to its verb (I'm, I've, I'll, I'd), with either apostrophe.
fn is_i(w: &str) -> bool {
    w == "I" || w.strip_prefix("I'").or_else(|| w.strip_prefix("I\u{2019}")).is_some_and(|rest| matches!(rest, "m" | "ve" | "ll" | "d"))
}

/// A search's mode for its scope line: `search "q"`, plus
/// ` · names first: Cubic` when the query held proper names.
pub fn semantic_mode(query: &str) -> String {
    let n = names(query);
    if n.is_empty() {
        format!("search \"{query}\"")
    } else {
        format!("search \"{query}\" · names first: {}", n.join(", "))
    }
}

/// "answered: 84A04827 (2 replies), 1B2C3D4E (1 reply)", for a list of lines, which has
/// no room beside each to say so; nothing where none has been.
pub fn answered_line(answered: &[(String, usize)]) -> Option<String> {
    let each: Vec<String> = answered.iter().map(|(id, n)| format!("{} ({})", id, count(*n, "reply", "replies"))).collect();
    (!each.is_empty()).then(|| format!("answered: {}", each.join(", ")))
}

/// How many of `names` appear in `text` verbatim (case kept).
pub fn names_in(names: &[String], text: &str) -> usize {
    names.iter().filter(|n| text.contains(n.as_str())).count()
}

/// One matching line, with the memory it came from.
#[derive(Debug, Clone)]
pub struct Hit {
    pub memory_uuid: String,
    pub created_at: String,
    /// The chapter, in stores that record one; `None` here.
    pub chapter: Option<i64>,
    pub line: String,
}

/// The lines found, and how many memories matched in all — which may be more
/// than the lines shown, when the limit cut the list.
#[derive(Debug, Clone, Default)]
pub struct Dig {
    pub hits: Vec<Hit>,
    pub memories: usize,
    pub lines: usize,
}

impl Dig {
    /// Add one memory's text: counted if it qualifies, its lines kept while
    /// there is room under `limit`.
    pub fn take(&mut self, terms: &Terms, uuid: &str, created_at: &str, chapter: Option<i64>, text: &str, limit: usize) {
        if !terms.all_in(text) {
            return;
        }
        self.memories += 1;
        for line in terms.matching_lines(text) {
            self.lines += 1;
            if self.hits.len() < limit {
                self.hits.push(Hit {
                    memory_uuid: uuid.to_string(),
                    created_at: created_at.to_string(),
                    chapter,
                    line,
                });
            }
        }
    }

    /// The scope line's mode: `grep "Cubic" · 3 lines in 2 memories`, with
    /// `(first N shown)` when the limit cut it.
    pub fn mode(&self, terms: &Terms) -> String {
        let shown = if self.hits.len() < self.lines {
            format!(" (first {} shown)", self.hits.len())
        } else {
            String::new()
        };
        format!(
            "{} · {} {} in {} {}{shown}",
            terms.describe(),
            self.lines,
            if self.lines == 1 { "line" } else { "lines" },
            self.memories,
            if self.memories == 1 { "memory" } else { "memories" },
        )
    }
}

/// What a result set points onward to (search feature 4): proper names
/// that recur in the hits but were not asked for, and ids the hits cite.
/// Read from the returned text only, so it costs nothing to keep.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Harvest {
    /// `(name, times seen)`, most seen first.
    pub names: Vec<(String, usize)>,
    /// `XXXXXXXX:YYYYYYYY` addresses and bare 8-hex memory ids.
    pub pointers: Vec<String>,
    /// Addresses in the text that lead nowhere here. They may name a folder elsewhere,
    /// so they're labeled and not hidden.
    pub not_found: Vec<String>,
}

impl Harvest {
    /// Harvest `texts` (the hits as returned). A name is a Capitalized word
    /// that does not open a sentence, looks like a word rather than code
    /// ([`name_shaped`]), appears in at least two different hits, and is not
    /// in `query`.
    /// A pointer is two 8-hex groups joined by `:`, or one 8-hex word holding
    /// both a digit and a letter (so dates and words are not ids); the hits'
    /// own ids (`own`) are not pointers onward.
    pub fn of(texts: &[&str], query: &str, own: &[String]) -> Self {
        let asked: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '-')
            .map(|w| w.to_lowercase())
            .collect();
        let own: Vec<String> = own.iter().map(|u| u.chars().take(8).collect::<String>().to_lowercase()).collect();
        let mut names: Vec<(String, usize)> = Vec::new();
        let mut pointers: Vec<String> = Vec::new();
        for text in texts {
            // Counted once per hit: a heading repeated inside one memory
            // (a table's columns, say) is not a name recurring across them.
            let mut seen_here: Vec<String> = Vec::new();
            for line in text.lines() {
                let mut sentence_start = true;
                for raw in line.split_whitespace() {
                    let word = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != ':' && c != '-');
                    let word = word.trim_end_matches(|c: char| c == ':' || c == '-');
                    if let Some(p) = pointer(word) {
                        if !own.contains(&p[..8].to_lowercase()) && !pointers.contains(&p) {
                            pointers.push(p);
                        }
                    } else {
                        let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
                        // A possessive is the name it belongs to: Sam's is Sam.
                        let w = w.strip_suffix("'s").or_else(|| w.strip_suffix("’s")).unwrap_or(w);
                        if !sentence_start && !is_function_word(w) && name_shaped(w) && !asked.contains(&w.to_lowercase())
                            && !is_calendar_word(w) && !seen_here.iter().any(|s| s == w)
                        {
                            seen_here.push(w.to_string());
                            match names.iter_mut().find(|(n, _)| n == w) {
                                Some((_, k)) => *k += 1,
                                None => names.push((w.to_string(), 1)),
                            }
                        }
                    }
                    sentence_start = raw.ends_with(['.', '!', '?', ':']);
                }
            }
        }
        names.retain(|(_, k)| *k >= 2);
        // A name in nearly every hit is the background of this store (its
        // owner, its product), not a next hop.
        if texts.len() >= 4 {
            names.retain(|(_, k)| *k * 4 < texts.len() * 3);
        }
        names.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        names.truncate(8);
        pointers.truncate(12);
        Harvest { names, pointers, not_found: Vec::new() }
    }

    /// Separate the pointers that lead somewhere from those that don't. A memory can't be
    /// edited, so an address in its text outlives whatever it named.
    pub fn resolving(self, db: &crate::db::DatabaseManager) -> Self {
        if self.pointers.is_empty() {
            return self;
        }
        let folders = crate::folders::Registry::from_env().scan().folders;
        self.resolving_in(db, &folders)
    }

    /// As `resolving`, against these folders.
    pub fn resolving_in(mut self, db: &crate::db::DatabaseManager, folders: &[crate::folders::Folder]) -> Self {
        if self.pointers.is_empty() {
            return self;
        }
        // A pointer more than one memory shares is refused as ambiguous when it is
        // opened, but it does lead somewhere. Any other failure to look one up leads
        // nowhere a reader can go.
        let in_db = |db: &crate::db::DatabaseManager, id: &str| match db.get_by_uuid_prefix(&id.to_lowercase()) {
            Ok(found) => found.is_some(),
            Err(why) => why.starts_with(crate::db::AMBIGUOUS_PREFIX),
        };
        let resolves = |p: &String| match p.split_once(':') {
            Some((folder, memory)) => folders
                .iter()
                .find(|f| f.short_id().eq_ignore_ascii_case(folder))
                .and_then(|f| crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).ok())
                .is_some_and(|other| in_db(&other, memory)),
            None => in_db(db, p) || folders.iter().any(|f| f.short_id().eq_ignore_ascii_case(p)),
        };
        let (mut live, dead): (Vec<String>, Vec<String>) = std::mem::take(&mut self.pointers).into_iter().partition(resolves);
        // A bare ID that isn't here may be a memory in another folder, written before
        // addresses carried their folder. Each other folder is opened once and asked for
        // all of them; one that is found is shown as its full address, which opens it.
        let (bare, mut dead): (Vec<String>, Vec<String>) = dead.into_iter().partition(|p| !p.contains(':'));
        let mut found: Vec<(String, Vec<String>)> = bare.iter().map(|p| (p.clone(), Vec::new())).collect();
        if !found.is_empty() {
            let here = std::fs::canonicalize(&db.db_path).ok();
            for f in folders {
                if std::fs::canonicalize(&f.db_path).ok() == here {
                    continue;
                }
                // Read-only and light: this runs over every folder, so it only asks the
                // memories table, and a folder it can't read is passed over.
                // The same refusals as every read-only open (a FIFO in place of the file
                // would hang it).
                let Ok(conn) = crate::folders::open_read_only(&f.db_path) else { continue };
                let _ = conn.busy_timeout(std::time::Duration::from_millis(200));
                // A range on the key, which its index answers: LIKE ignores case, and so
                // reads every row. IDs are kept upper-case; the lower-case range is for
                // files written elsewhere. A row whose time or words can't be read would
                // only fail to open, so it isn't offered, as in the folder itself.
                let Ok(mut ask) = conn.prepare(
                    "SELECT 1 FROM memories WHERE ((memory_uuid >= ?1 AND memory_uuid < ?1 || '.') \
                     OR (memory_uuid >= ?2 AND memory_uuid < ?2 || '.')) \
                     AND typeof(created_at) = 'text' AND json_valid(payload) LIMIT 1",
                ) else { continue };
                for (id, at) in found.iter_mut() {
                    if ask.exists([id.to_uppercase(), id.to_lowercase()]).unwrap_or(false) {
                        at.push(format!("{}:{}", f.short_id(), id.to_uppercase()));
                    }
                }
            }
        }
        for (id, at) in found {
            if at.is_empty() {
                dead.push(id);
            } else {
                for a in at {
                    if !live.iter().any(|l| l.eq_ignore_ascii_case(&a)) {
                        live.push(a);
                    }
                }
            }
        }
        self.pointers = live;
        self.not_found = dead;
        self
    }

    /// The closing lines, before the scope: `names seen: Cubic (3), Devin (2)`
    /// and `pointers: 00000000:87C1FADC, 13625F6B`. Empty parts are left out.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.names.is_empty() {
            let n: Vec<String> = self.names.iter().map(|(n, k)| format!("{n} ({k})")).collect();
            out.push(format!("names seen: {}", n.join(", ")));
        }
        if !self.pointers.is_empty() {
            out.push(format!("pointers: {}", self.pointers.join(", ")));
        }
        if !self.not_found.is_empty() {
            out.push(format!("pointers not found here: {}", self.not_found.join(", ")));
        }
        out
    }
}

/// `1 folder`, `2 folders`.
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

/// Whether `w` looks like a proper name and not code: a capital, then
/// letters (a hyphen or apostrophe may join two parts, as in Jean-Luc or
/// O'Brien), at most two capitals (McCoy, Jean-Luc), and no digit, `_`,
/// `=`, path or dot. Found on a Windows store: Get-CimInstance,
/// Win32_OperatingSystem and TotalVirtualMemorySize were offered as names.
fn name_shaped(w: &str) -> bool {
    let mut chars = w.chars();
    if !chars.next().is_some_and(|c| c.is_uppercase()) || w.chars().count() < 2 {
        return false;
    }
    if !w.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\'') {
        return false;
    }
    // Three capitals or more is an identifier (Get-CimInstance,
    // TotalVirtualMemorySize); a name has one or two (Jean-Luc, McCoy).
    w.chars().filter(|c| c.is_uppercase()).count() <= 2 && w.chars().any(|c| c.is_lowercase())
}

/// Words that start a clause and are capitalised for grammar, caught when a
/// quote or dash hides the sentence start ("— What we found").
fn is_function_word(w: &str) -> bool {
    const FW: [&str; 34] = [
        "a", "an", "the", "this", "that", "these", "those", "it", "its", "we", "our", "you", "your",
        "he", "she", "they", "i", "my", "what", "when", "where", "who", "why", "how", "which", "and",
        "but", "or", "if", "so", "then", "there", "here", "not",
    ];
    let w = w.to_lowercase();
    // A contraction is the word before its apostrophe: I'm is I, We've is we. And a
    // word ending n't (Don't, Isn't) is never a name. O'Brien is neither.
    let head = w.split(['\'', '’']).next().unwrap_or(&w);
    FW.contains(&w.as_str()) || FW.contains(&head) || w.ends_with("n't") || w.ends_with("n’t")
}

/// Month and weekday names, whole or short ("Sep 2026", "on Tuesday"):
/// capitalised by the calendar, not because they name anyone.
fn is_calendar_word(w: &str) -> bool {
    const SHORT: [&str; 20] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec",
        "mon", "tue", "wed", "thu", "fri", "sat", "sun",
    ];
    const FULL: [&str; 18] = [
        "january", "february", "march", "april", "june", "july", "august", "september", "october",
        "november", "december", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday",
    ];
    let l = w.to_lowercase();
    SHORT.contains(&l.as_str()) || FULL.contains(&l.as_str())
}

/// `word` as a pointer: `XXXXXXXX:YYYYYYYY`, or a bare 8-hex id with at
/// least one digit and one letter. Kept in the case it was written.
fn pointer(word: &str) -> Option<String> {
    let hex8 = |s: &str| s.len() == 8 && s.chars().all(|c| c.is_ascii_hexdigit());
    if let Some((a, b)) = word.split_once(':') {
        return (hex8(a) && hex8(b)).then(|| word.to_string());
    }
    let mixed = word.chars().any(|c| c.is_ascii_digit()) && word.chars().any(|c| c.is_ascii_alphabetic());
    (hex8(word) && mixed).then(|| word.to_string())
}

/// `line` cut to [`LINE_MAX`] characters, keeping the match at byte `at` of
/// its lowercase form in view. Lowercasing can shift byte offsets, and turn one
/// character into two (İ), so the cut is made by characters on the original.
fn clip(line: &str, at: usize) -> String {
    let n = line.chars().count();
    if n <= LINE_MAX {
        return line.to_string();
    }
    // The original characters whose lowercase forms come before the match.
    let mut lower_bytes = 0;
    let at_char = line
        .chars()
        .take_while(|c| {
            lower_bytes += c.to_lowercase().map(char::len_utf8).sum::<usize>();
            lower_bytes <= at
        })
        .count();
    let start = at_char.saturating_sub(LINE_MAX / 3);
    let end = (start + LINE_MAX).min(n);
    let start = end.saturating_sub(LINE_MAX);
    let body: String = line.chars().skip(start).take(end - start).collect();
    format!("{}{}{}", if start > 0 { "…" } else { "" }, body, if end < n { "…" } else { "" })
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    /// A bare ID that names a memory in another folder is shown as its full address;
    /// one found nowhere stays "not found here"; the folder's own memories aren't
    /// looked for elsewhere.
    #[test]
    fn a_bare_pointer_into_another_folder_becomes_its_address() {
        let tmp = tempfile::TempDir::new().unwrap();
        let reg = crate::folders::Registry::new(tmp.path());
        let work = reg.create("Work", "", None).unwrap();
        let home = reg.create("Home", "", None).unwrap();
        let wdb = crate::db::DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        let hdb = crate::db::DatabaseManager::new(&home.db_path.to_string_lossy()).unwrap();
        let put = |db: &crate::db::DatabaseManager, id: &str| {
            rusqlite::Connection::open(&db.db_path).unwrap().execute(
                "INSERT INTO memories (memory_uuid, payload, created_at) VALUES (?1, ?2, datetime('now'))",
                rusqlite::params![format!("{id}-0000-4000-A000-000000000001"), r#"{"content":"c","gist":"g"}"#],
            ).unwrap();
        };
        put(&hdb, "A1B2C3D4");
        put(&wdb, "C3D4E5F6");
        let folders = reg.scan().folders;
        let h = Harvest { pointers: vec!["A1B2C3D4".into(), "B2C3D4E5".into(), "C3D4E5F6".into()], ..Default::default() };
        let h = h.resolving_in(&wdb, &folders);
        assert_eq!(h.pointers, vec!["C3D4E5F6".to_string(), format!("{}:A1B2C3D4", home.short_id())]);
        assert_eq!(h.not_found, vec!["B2C3D4E5".to_string()]);
        // Lower-case input, an ID only in the middle of another folder's uuid, and a folder
        // that isn't a database: found, not found, and passed over.
        rusqlite::Connection::open(&hdb.db_path).unwrap().execute(
            "INSERT INTO memories (memory_uuid, payload, created_at) VALUES ('FFFF0000-0000-4000-A000-B1B2C3D40001', '{}', datetime('now'))", [],
        ).unwrap();
        let junk = reg.create("Junk", "", None).unwrap();
        std::fs::write(&junk.db_path, b"not a database").unwrap();
        let folders2: Vec<_> = folders.iter().cloned().chain(std::iter::once(junk.clone())).collect();
        let h = Harvest { pointers: vec!["a1b2c3d4".into(), "B1B2C3D4".into()], ..Default::default() }.resolving_in(&wdb, &folders2);
        assert_eq!(h.pointers, vec![format!("{}:A1B2C3D4", home.short_id())], "{:?}", h);
        assert_eq!(h.not_found, vec!["B1B2C3D4".to_string()]);
        // Stored lower-case by another writer: found by the second range. A row whose time
        // or words can't be read isn't offered.
        let raw = |sql: &str| rusqlite::Connection::open(&hdb.db_path).unwrap().execute(sql, []).unwrap();
        raw("INSERT INTO memories (memory_uuid, payload, created_at) VALUES ('d4e5f6a1-0000-4000-a000-000000000001', '{}', datetime('now'))");
        raw("INSERT INTO memories (memory_uuid, payload, created_at) VALUES ('E5F6A1B2-0000-4000-A000-000000000001', '{}', X'00')");
        raw("INSERT INTO memories (memory_uuid, payload, created_at) VALUES ('F6A1B2C3-0000-4000-A000-000000000001', 'not json', datetime('now'))");
        let h = Harvest { pointers: vec!["D4E5F6A1".into(), "E5F6A1B2".into(), "F6A1B2C3".into()], ..Default::default() }.resolving_in(&wdb, &folders);
        assert_eq!(h.pointers, vec![format!("{}:D4E5F6A1", home.short_id())], "{:?}", h);
        assert_eq!(h.not_found, vec!["E5F6A1B2".to_string(), "F6A1B2C3".to_string()]);
        // Written both ways in one text, it is offered once.
        let full = format!("{}:A1B2C3D4", home.short_id());
        let h = Harvest { pointers: vec![full.clone(), "A1B2C3D4".into()], ..Default::default() }.resolving_in(&wdb, &folders);
        assert_eq!(h.pointers, vec![full]);
        // The same ID in two other folders is offered as both addresses.
        let third = reg.create("Third", "", None).unwrap();
        put(&crate::db::DatabaseManager::new(&third.db_path.to_string_lossy()).unwrap(), "A1B2C3D4");
        let h = Harvest { pointers: vec!["A1B2C3D4".into()], ..Default::default() }.resolving_in(&wdb, &reg.scan().folders);
        assert_eq!(h.pointers.len(), 2, "{:?}", h.pointers);
        assert!(h.not_found.is_empty());
    }

    #[test]
    fn a_contraction_is_not_a_name() {
        let hits = ["Then I'm sure Dana said so. We've met O'Brien.", "And I'm told Dana agreed. Don't ask; We've seen O'Brien."];
        let h = Harvest::of(&hits, "anything", &[]);
        let names: Vec<&str> = h.names.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Dana", "O'Brien"]);
    }

    use super::*;

    #[test]
    fn names_are_quoted_terms_and_capitals_past_the_first_word() {
        assert!(names("third-party reviewers past week").is_empty());
        assert_eq!(names("reviews from Cubic last week"), ["Cubic"]);
        assert!(names("Cubic reviews").is_empty(), "the first word is capitalised by grammar");
        assert_eq!(names("what did \"cubic\" say"), ["cubic"]);
        assert!(names("what stayed the same when I moved, and I'm glad I\u{2019}ve kept what I'll need; I'd say").is_empty(), "I is no name");
        assert_eq!(names("what did \"I\" mean to Ivan, I.e. the I/O and I'Anson"), ["I", "Ivan", "I.e", "I/O", "I'Anson"]);
        assert_eq!(names("\"Cubic\" and Devin, on PR-123?"), ["Cubic", "Devin", "PR-123"]);
        assert_eq!(names_in(&names("from Cubic and Devin"), "Cubic said so; cubic is a shape"), 1);
    }

    #[test]
    fn harvest_names_recur_and_pointers_point_onward() {
        let hits = [
            "Cubic reviewed it. Then Devin and Cubic argued.",
            "We asked Devin about 00000000:87C1FADC and 13625F6B.",
            "In March the date 20260930 is not an id; DEADBEEF has no digit; 0123ABCD is ours.",
        ];
        let h = Harvest::of(&hits, "what did reviewers say", &["0123ABCD-0000".to_string()]);
        assert_eq!(h.names, [("Devin".to_string(), 2)], "Cubic opens a sentence once, so it is seen once mid-sentence");
        assert_eq!(h.pointers, ["00000000:87C1FADC", "13625F6B"]);
        assert_eq!(h.lines(), ["names seen: Devin (2)", "pointers: 00000000:87C1FADC, 13625F6B"]);
        let dated = Harvest::of(&["Shipped Sep 2026 and Sep 30.", "Met on Tuesday, then Tuesday again."], "", &[]);
        assert!(dated.names.is_empty(), "calendar words are not names: {:?}", dated.names);
        // Found on a Windows store: code and one memory's repeated headings
        // were offered as names.
        let code = Harvest::of(&[
            "Ran Get-CimInstance on Win32_OperatingSystem; TotalVirtualMemorySize was low. Set GENIUZ_STATION=C:\\path\\to.db first.",
            "Again Get-CimInstance and Win32_OperatingSystem. Columns: Name High Thermal Zone, then High Thermal Zone again.",
            "Asked McCoy and Jean-Luc.", "Then McCoy and Jean-Luc replied.",
        ], "", &[]);
        let got: Vec<&str> = code.names.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(got, ["Jean-Luc", "McCoy"], "{:?}", code.names);
        // SSH's caution (13625F6B:CB7E79C3): real surnames carry two capitals,
        // and the rule allows two. Checked, not assumed.
        for n in ["McDonald", "MacArthur", "DeShawn", "LaToya", "O'Brien", "DiCaprio", "Jean-Luc", "McCoy"] {
            assert!(name_shaped(n), "{n} must count as a name");
        }
        for n in ["Get-CimInstance", "TotalVirtualMemorySize", "Win32_OperatingSystem", "GENIUZ", "C:\\path"] {
            assert!(!name_shaped(n), "{n} is code, not a name");
        }
        // A real Find: possessives, a quoted "What", and names in every hit.
        let find = Harvest::of(&[
            "Asked Devin — What we found was Sam's note.",
            "Then Devin and Sam spoke. \"What next?\" said Sam.",
            "Then Sam wrote it.", "Again Sam, with Mara.", "And Sam with Mara.",
        ], "", &[]);
        let got: Vec<&str> = find.names.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(got, ["Devin", "Mara"], "{:?}", find.names);
        let asked = Harvest::of(&hits, "and Devin?", &[]);
        assert!(asked.names.is_empty(), "a name the query asked for is not news");
        assert!(Harvest::of(&[], "", &[]).lines().is_empty());
    }

    /// A pointer two memories share leads somewhere: it is not "not found", though
    /// opening it by those eight characters is refused as ambiguous.
    #[test]
    fn a_pointer_two_memories_share_is_not_reported_missing() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db.db_path).unwrap();
        for id in ["AAAAAAAA-0000-0000-0000-000000000001", "AAAAAAAA-0000-0000-0000-000000000002"] {
            conn.execute(
                "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, '{\"content\":\"x\"}', datetime('now'), ?1)",
                [id],
            ).unwrap();
        }
        drop(conn);
        let h = Harvest { names: Vec::new(), pointers: vec!["AAAAAAAA".into(), "BBBBBBBB".into()], not_found: Vec::new() }
            .resolving(&db);
        assert_eq!(h.pointers, ["AAAAAAAA"]);
        assert_eq!(h.not_found, ["BBBBBBBB"]);
    }

    #[test]
    fn typed_terms_keep_quoted_phrases_whole() {
        assert_eq!(split_terms("Cubic \"pull request\"  PR"), ["Cubic", "pull request", "PR"]);
        assert!(split_terms("  \"\" ").is_empty());
    }

    #[test]
    fn every_term_must_appear_and_any_term_shows_a_line() {
        let t = Terms::parse(&["cubic", "PR"]).unwrap();
        let text = "Opening line\nCubic reviewed it.\nnothing here\nThe PR merged.";
        assert!(t.all_in(text));
        assert_eq!(t.matching_lines(text), ["Cubic reviewed it.", "The PR merged."]);
        assert!(!t.all_in("Cubic only"));
    }

    #[test]
    fn matching_is_case_blind_beyond_ascii() {
        let t = Terms::parse(&["ÄRGER"]).unwrap();
        assert!(t.all_in("kein ärger hier"));
        let (cond, params) = t.sql("x", 1);
        assert_eq!((cond.as_str(), params.len()), ("1", 0), "a non-ASCII term must not narrow in SQL");
    }

    #[test]
    fn the_sql_prefilter_escapes_wildcards() {
        let t = Terms::parse(&["50%", "a_b"]).unwrap();
        let (cond, params) = t.sql("content", 3);
        assert_eq!(cond, "content LIKE ?3 ESCAPE '\\' AND content LIKE ?4 ESCAPE '\\'");
        assert_eq!(params, ["%50\\%%", "%a\\_b%"]);
    }

    #[test]
    fn a_long_line_is_cut_around_its_match() {
        let t = Terms::parse(&["needle"]).unwrap();
        let line = format!("{}needle{}", "a".repeat(500), "b".repeat(500));
        let got = &t.matching_lines(&line)[0];
        assert!(got.contains("needle") && got.starts_with('…') && got.ends_with('…'), "{got}");
        assert!(got.chars().count() <= LINE_MAX + 2);
    }

    /// The line shown is trimmed: its indent, and letters whose lowercase is longer
    /// (İ), don't move the cut past the match.
    #[test]
    fn a_deeply_indented_long_line_keeps_its_match_in_view() {
        let t = Terms::parse(&["needle"]).unwrap();
        for before in [" ".repeat(100), "\t".repeat(100), format!("{} ", "İ".repeat(100))] {
            let line = format!("{before}needle {}", "x".repeat(500));
            let got = &t.matching_lines(&line)[0];
            assert!(got.contains("needle"), "{got}");
        }
    }

    #[test]
    fn the_dig_counts_past_its_limit_and_says_so() {
        let t = Terms::parse(&["x"]).unwrap();
        let mut d = Dig::default();
        d.take(&t, "A", "t", None, "x1\nx2", 3);
        d.take(&t, "B", "t", None, "x3\nx4", 3);
        d.take(&t, "C", "t", None, "nothing", 3);
        assert_eq!((d.hits.len(), d.lines, d.memories), (3, 4, 2));
        assert_eq!(d.mode(&t), "grep \"x\" · 4 lines in 2 memories (first 3 shown)");
        assert!(Terms::parse(&["  "]).is_err());
    }
}
