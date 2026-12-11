//! Whether a folder's file is sound: SQLite's own integrity check, and the guards
//! (the triggers in schema.sql) that keep a memory from being changed or removed.
//! The file is opened read-only and nothing is applied to it: a check must not
//! change the thing it checks. Nothing here repairs anything.

use super::*;

/// The most problems from the integrity check that are kept; more is said, not listed.
pub const MOST_PROBLEMS: usize = 20;

/// What a check of one file found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Checked {
    /// What SQLite's integrity check reported, at most [`MOST_PROBLEMS`]; empty when it
    /// said "ok". A part of the check that could not run on a file that was read says why here.
    pub integrity: Vec<String>,
    /// More problems were found than are listed.
    pub integrity_cut: bool,
    /// Guards the schema defines that the file doesn't have. Without them nothing
    /// stops a memory being edited, so the folder is not sound even if SQLite is content.
    pub guards_missing: Vec<String>,
    /// Guards the file has by name whose words aren't the schema's: a guard rewritten
    /// to do nothing guards nothing. Other triggers and views aren't looked at.
    pub guards_changed: Vec<String>,
    /// Tables every folder has from its first day that the file doesn't: without
    /// `memories` it holds none, and its guards are gone with it.
    pub tables_missing: Vec<String>,
}

impl Checked {
    pub fn sound(&self) -> bool {
        self.integrity.is_empty() && self.guards_missing.is_empty() && self.guards_changed.is_empty()
            && self.tables_missing.is_empty()
    }
}

impl Folder {
    /// Check this folder's file, reading it only. `Err` when it couldn't be checked
    /// (it couldn't be opened, or another program held it past the wait), with the
    /// reason: that says nothing about whether it is sound.
    pub fn check(&self) -> Result<Checked, String> {
        check_file(&self.db_path)
    }
}

/// Check the file at `db`, reading it only; `Err` when it couldn't be checked.
pub fn check_file(db: &Path) -> Result<Checked, String> {
    let mut out = Checked::default();
    let conn = open_read_only(db)?;
    // As long as the other reads of a folder wait for a writer to finish.
    conn.busy_timeout(std::time::Duration::from_secs(30))
        .map_err(|e| format!("Couldn't open {}: {}", db.display(), e))?;
    let rows: Result<Vec<String>, _> = conn
        .prepare(&format!("PRAGMA integrity_check({})", MOST_PROBLEMS + 1))
        .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(0))?.collect());
    match rows {
        Ok(rows) if rows == ["ok"] => {}
        Ok(mut rows) => {
            out.integrity_cut = rows.len() > MOST_PROBLEMS;
            rows.truncate(MOST_PROBLEMS);
            out.integrity = rows;
        }
        Err(e) if not_read(&e) => return Err(format!("Couldn't read {}: {}", db.display(), e)),
        Err(e) => out.integrity.push(format!("Couldn't run the integrity check: {}", e)),
    }
    match missing(&conn) {
        Ok((tables, guards)) => (out.tables_missing, out.guards_missing) = (tables, guards),
        Err(e) if not_read(&e) => return Err(format!("Couldn't read {}: {}", db.display(), e)),
        Err(e) => out.integrity.push(format!("Couldn't read its guards: {}", e)),
    }
    // What Geniuz didn't write, compared word for word with the schema, as import does.
    match super::import::triggers_and_views_of_its_own(&conn) {
        Ok(theirs) => {
            out.guards_changed = guards()
                .into_iter()
                .filter(|(name, _)| theirs.iter().any(|t| t.eq_ignore_ascii_case(name)))
                .map(|(name, _)| name.to_string())
                .collect()
        }
        Err(e) => out.integrity.push(format!("Couldn't read its guards: {}", e)),
    }
    Ok(out)
}

/// An error that means the file wasn't read (it couldn't be opened, or another
/// program held it), rather than that what was read is damaged.
fn not_read(e: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::*;
    matches!(e.sqlite_error_code(), Some(CannotOpen | DatabaseBusy | DatabaseLocked | PermissionDenied))
}

/// The tables every folder has had since 4.0. The others came later and are made by
/// the first ordinary open of an older file.
const FIRST_TABLES: [&str; 2] = ["_meta", "memories"];

/// The guards schema.sql creates, each with the table it guards, in its order.
pub fn guards() -> Vec<(&'static str, &'static str)> {
    let word = |s: &'static str| s.split(|c: char| !(c.is_alphanumeric() || c == '_')).find(|w| !w.is_empty()).unwrap_or("");
    crate::db::SCHEMA
        .split("CREATE TRIGGER IF NOT EXISTS ")
        .skip(1)
        .filter_map(|rest| {
            let name = word(rest);
            let (_, after_on) = rest.split_once(" ON ")?;
            Some((name, word(after_on)))
        })
        .collect()
}

/// The first tables, and the guards, missing from the file. A guard on a table the file
/// doesn't have is not counted: on a table added later (a file from before images)
/// there is nothing there to guard, and the first ordinary open creates both; a
/// missing first table is said as such.
fn missing(conn: &Connection) -> rusqlite::Result<(Vec<String>, Vec<String>)> {
    let mut stmt = conn.prepare("SELECT type, name FROM sqlite_master WHERE type IN ('table', 'trigger')")?;
    let present: Vec<(String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let has = |kind: &str, name: &str| present.iter().any(|(k, n)| k == kind && n.eq_ignore_ascii_case(name));
    let tables = FIRST_TABLES.into_iter().filter(|t| !has("table", t)).map(str::to_string).collect();
    let guards = guards()
        .into_iter()
        .filter(|(name, table)| has("table", table) && !has("trigger", name))
        .map(|(name, _)| name.to_string())
        .collect();
    Ok((tables, guards))
}

/// What a check of every folder leaves out, each with the place and the reason, in
/// the words every listing across folders uses: what [`not_searched`] names, with a
/// blocked copy named by its file rather than its name, and folders whose file
/// couldn't be opened.
pub fn not_checked(scan: &Scan) -> Vec<(String, String)> {
    let mut blocked = scan.blocked.iter().peekable();
    let mut out: Vec<(String, String)> = not_searched(scan)
        .into_iter()
        .map(|(place, why)| match blocked.peek() {
            // not_searched names blocked copies in the scan's order, by name.
            Some(b) if b.name == place && b.reason == why => (blocked.next().unwrap().db_path.display().to_string(), why),
            _ => (place, why),
        })
        .collect();
    for (db, why) in &scan.unreadable {
        let place = db.display().to_string();
        if !out.iter().any(|(p, _)| *p == place) {
            out.push((place, why.clone()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Registry) {
        let tmp = tempfile::TempDir::new().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        std::fs::create_dir_all(tmp.path().join("home")).unwrap();
        (tmp, reg)
    }

    fn keep(f: &Folder, text: &str) {
        crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap()
            .keep_with_backend(text, text, None, None).unwrap();
    }

    #[test]
    fn the_guards_are_the_triggers_schema_sql_creates() {
        let all = guards();
        assert_eq!(all.len(), 9, "{all:?}");
        for g in [("prevent_memory_update", "memories"), ("prevent_memory_delete", "memories"),
                  ("prevent_memory_replace", "memories"), ("prevent_image_update", "images"),
                  ("memory_image_must_exist", "memory_images")] {
            assert!(all.contains(&g), "{g:?} in {all:?}");
        }
    }

    /// A sound folder, and an empty one, are sound; checking changes not a byte of the
    /// file. (SQLite may leave an empty write-ahead log and its index beside it, as any
    /// reader of the folder does; nothing is written to either.)
    #[test]
    fn a_check_finds_a_sound_folder_sound_and_changes_nothing() {
        let (_tmp, reg) = setup();
        let empty = reg.create("Empty", "", None).unwrap();
        let work = reg.create("Work", "", None).unwrap();
        keep(&work, "a memory");
        for f in [&empty, &work] {
            let before = std::fs::read(&f.db_path).unwrap();
            let c = f.check().unwrap();
            assert!(c.sound(), "{c:?}");
            assert_eq!(std::fs::read(&f.db_path).unwrap(), before, "the file is only read");
            let wal = f.db_path.with_file_name("memory.db-wal");
            assert_eq!(std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0), 0, "nothing was written");
        }
    }

    /// The triggers are what keep a memory from being edited: a file without one is
    /// not sound for Geniuz, though SQLite finds nothing wrong with it.
    #[test]
    fn a_folder_without_a_guard_is_not_sound() {
        let (_tmp, reg) = setup();
        let work = reg.create("Work", "", None).unwrap();
        keep(&work, "a memory");
        Connection::open(&work.db_path).unwrap().execute_batch("DROP TRIGGER prevent_memory_update;").unwrap();
        let before = std::fs::read(&work.db_path).unwrap();
        let c = work.check().unwrap();
        assert_eq!(c.guards_missing, vec!["prevent_memory_update".to_string()]);
        assert!(c.integrity.is_empty() && !c.sound(), "{c:?}");
        assert_eq!(std::fs::read(&work.db_path).unwrap(), before, "the guard is not put back by a check");
    }

    /// A guard with its name but other words guards nothing: it is said to be changed.
    #[test]
    fn a_folder_whose_guard_was_rewritten_is_not_sound() {
        let (_tmp, reg) = setup();
        let work = reg.create("Work", "", None).unwrap();
        keep(&work, "a memory");
        Connection::open(&work.db_path).unwrap().execute_batch(
            "DROP TRIGGER prevent_memory_delete;
             CREATE TRIGGER prevent_memory_delete BEFORE DELETE ON memories BEGIN SELECT 1; END;").unwrap();
        let c = work.check().unwrap();
        assert!(!c.sound(), "{c:?}");
        assert_eq!(c.guards_changed, vec!["prevent_memory_delete".to_string()]);
        assert!(c.guards_missing.is_empty() && c.integrity.is_empty(), "{c:?}");
    }

    /// A file from before images has neither the tables nor their guards: nothing is missing.
    #[test]
    fn a_folder_from_before_images_lacks_no_guard() {
        let (_tmp, reg) = setup();
        let work = reg.create("Work", "", None).unwrap();
        Connection::open(&work.db_path).unwrap().execute_batch(
            "DROP VIEW image_info; DROP VIEW memory_image; DROP TABLE memory_images; DROP TABLE images;").unwrap();
        assert!(work.check().unwrap().sound(), "{:?}", work.check());
    }

    /// A file whose memories table is gone holds no memories at all: SQLite finds nothing
    /// wrong, and there are no guards to miss, but it is not sound.
    #[test]
    fn a_folder_without_its_memories_table_is_not_sound() {
        let (_tmp, reg) = setup();
        let work = reg.create("Work", "", None).unwrap();
        keep(&work, "a memory");
        Connection::open(&work.db_path).unwrap().execute_batch("DROP TABLE memories;").unwrap();
        let c = work.check().unwrap();
        assert_eq!(c.tables_missing, vec!["memories".to_string()], "{c:?}");
        assert!(!c.sound(), "{c:?}");
    }

    /// Damage the integrity check finds is listed, every row of it up to the cap.
    #[test]
    fn damage_is_listed_row_by_row_and_the_list_is_capped() {
        let (_tmp, reg) = setup();
        let work = reg.create("Work", "", None).unwrap();
        for i in 0..30 {
            keep(&work, &format!("memory {i}"));
        }
        // An index whose entries no longer match its table: every row is reported.
        {
            let conn = Connection::open(&work.db_path).unwrap();
            conn.execute_batch("PRAGMA writable_schema = ON;").unwrap();
            conn.execute(
                "UPDATE sqlite_master SET sql = 'CREATE INDEX idx_memories_parent ON memories(created_at)' WHERE name = 'idx_memories_parent'",
                [],
            ).unwrap();
        }
        let c = work.check().unwrap();
        assert!(!c.sound());
        assert_eq!(c.integrity.len(), MOST_PROBLEMS, "{c:?}");
        assert!(c.integrity_cut);
        assert!(c.integrity.iter().all(|r| r.contains("idx_memories_parent")), "{c:?}");

        // A file that is not a database at all is not sound, with the reason.
        std::fs::write(&work.db_path, vec![7u8; 4096]).unwrap();
        let c = work.check().unwrap();
        assert!(!c.sound() && c.integrity[0].contains("not a database"), "{c:?}");
    }

    /// A file that couldn't be opened wasn't checked: that is said as such, with the
    /// reason, and is not reported as damage.
    #[test]
    fn a_file_that_cannot_be_opened_is_not_checked_rather_than_damaged() {
        let (_tmp, reg) = setup();
        let work = reg.create("Work", "", None).unwrap();
        std::fs::rename(&work.db_path, work.db_path.with_extension("aside")).unwrap();
        let why = work.check().unwrap_err();
        assert!(why.contains("unable to open"), "{why}");
    }

    /// What can't be checked is named with its place and reason; a blocked copy by its file.
    #[test]
    fn what_cannot_be_checked_is_named_with_its_reason() {
        let db = PathBuf::from("/x/Work/memory.db");
        let other = PathBuf::from("/y/Work/memory.db");
        let scan = Scan {
            unavailable: vec![PathBuf::from("/Volumes/Archive")],
            blocked: vec![Blocked { uuid: "U".into(), name: "Work".into(), db_path: db.clone(), other, reason: "has two copies".into() }],
            unreadable: vec![(PathBuf::from("/z/Old/memory.db"), "Couldn't open /z/Old/memory.db: unable to open database file".into())],
            ..Default::default()
        };
        let got = not_checked(&scan);
        assert_eq!(got, vec![
            ("/Volumes/Archive".to_string(), "can't be reached right now".to_string()),
            (db.display().to_string(), "has two copies".to_string()),
            // In the words every listing across folders uses: the place is named once.
            ("/z/Old/memory.db".to_string(), "can't be opened: unable to open database file".to_string()),
        ]);
    }
}
