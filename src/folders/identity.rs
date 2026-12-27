//! A folder's identity: the `_meta` table in its `memory.db`, read without changing
//! the file, and stamped once on a store that has none.

use super::*;

#[cfg(test)]
thread_local! {
    /// How many times this thread has opened a folder's file read-only, which is how a
    /// listing opens it, so a test can say which files a listing opened.
    pub(super) static OPENED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Why SQLite must not be let open the file at `db`, if it must not. To read a file
/// SQLite opens it, and the journal beside it when one is there, and waits. A pipe
/// under either name with nobody writing to it would hold this program for good: a
/// listing would never come back, nor any after it in a window. A folder's directory
/// can be one that others write in, so both are looked at first, and anything there
/// that is not a file (a pipe, a directory) is a reason not to open. One put there
/// after the look still gets through; closing that would take SQLite itself opening
/// without waiting. The log and the index are not looked at: SQLite opens those in a
/// way that does not wait (measured: a pipe under either name leaves a listing
/// running).
///
/// SQLite follows a link to the file before it looks for a journal, so the journal it
/// would open is beside the file and not beside the link, and that is where this
/// looks. What is beside a link is not SQLite's to open, and is no reason.
fn not_a_file_to_open(db: &Path) -> Option<String> {
    let odd = |p: &Path| std::fs::metadata(p).is_ok_and(|m| !m.is_file());
    if odd(db) {
        return Some(format!("Couldn't open {}: it is not a file", db.display()));
    }
    let real = std::fs::canonicalize(db).unwrap_or_else(|_| db.to_path_buf());
    let mut journal = real.into_os_string();
    journal.push("-journal");
    let journal = PathBuf::from(journal);
    if odd(&journal) {
        return Some(format!(
            "Couldn't open {}: {} beside it is not a file",
            db.display(),
            journal.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    None
}

pub(crate) fn open_read_only(db: &Path) -> Result<Connection, String> {
    if let Some(why) = not_a_file_to_open(db) {
        return Err(why);
    }
    #[cfg(test)]
    OPENED.with(|n| n.set(n.get() + 1));
    Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| format!("Couldn't open {}: {}", db.display(), e))
}

pub(super) fn open_read_write(db: &Path) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| format!("Couldn't open {}: {}", db.display(), e))?;
    conn.busy_timeout(std::time::Duration::from_secs(30))
        .map_err(|e| format!("Couldn't open {}: {}", db.display(), e))?;
    Ok(conn)
}

pub(super) fn get_meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM _meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

pub(super) fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute("INSERT OR REPLACE INTO _meta (key, value) VALUES (?1, ?2)", [key, value])
        .map(|_| ())
        .map_err(|e| format!("Couldn't save {}: {}", key, e))
}

/// Change a value and keep the old one beside it, dated, so a description's
/// history survives every edit.
pub(super) fn replace_meta(db: &Path, key: &str, value: &str) -> Result<(), String> {
    replace_all_meta(db, &[(key, value.to_string())])
}

/// [`replace_meta`] for several at once: all of them, or none.
pub(super) fn replace_all_meta(db: &Path, changes: &[(&str, String)]) -> Result<(), String> {
    let Some((first, _)) = changes.first() else { return Ok(()) };
    let mut conn = open_read_write(db)?;
    // Write-locked from the start: SQLite waits for another writer only before a
    // transaction's first statement, never when a read inside one turns into a write.
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| format!("Couldn't save {}: {}", first, e))?;
    for (key, value) in changes {
        replace_one(&tx, key, value)?;
    }
    tx.commit().map_err(|e| format!("Couldn't save {}: {}", first, e))
}

fn replace_one(tx: &Connection, key: &str, value: &str) -> Result<(), String> {
    if let Some(old) = get_meta(tx, key) {
        // The earlier wording is kept under key@time. Two changes in the same second
        // would share that key, so a later one is numbered (#2, #3) rather than lost.
        let stamp = format!("{}@{}", key, now());
        let mut n = 1;
        loop {
            let name = if n == 1 { stamp.clone() } else { format!("{}#{}", stamp, n) };
            let added = tx
                .execute("INSERT OR IGNORE INTO _meta (key, value) VALUES (?1, ?2)", [name, old.clone()])
                .map_err(|e| format!("Couldn't save {}: {}", key, e))?;
            if added == 1 {
                break;
            }
            n += 1;
        }
    }
    set_meta(tx, key, value)
}

/// The folder whose database is at `db`, read without changing anything on disk.
pub fn identity_at(db: &Path) -> Option<Folder> {
    read_identity(db)
}

/// Read a file's identity. `None` means it isn't a folder, or can't be read.
pub(super) fn read_identity(db: &Path) -> Option<Folder> {
    identity_from(&open_read_only(db).ok()?, db)
}

/// A name or a face as it is shown: as [`as_shown`] has it, and on one line. A list of
/// folders is read by line, by people and by AI tools, and a line separator in a name
/// (U+2028, U+2029: line breaks that are not control characters) would start a line that
/// reads as another folder. A memory's own words keep theirs.
pub(super) fn on_one_line(text: &str) -> String {
    as_shown(text, &[]).replace(['\u{2028}', '\u{2029}'], "\u{FFFD}")
}

pub(super) fn identity_from(conn: &Connection, db: &Path) -> Option<Folder> {
    let uuid = get_meta(conn, KEY_UUID)?;
    Some(Folder {
        name: on_one_line(&get_meta(conn, KEY_NAME).unwrap_or_else(|| uuid.chars().take(SHORT_ID).collect())),
        description: as_shown(&get_meta(conn, KEY_DESCRIPTION).unwrap_or_default().replace("\r\n", "\n"), &['\n', '\t']),
        face: on_one_line(&get_meta(conn, KEY_FACE).unwrap_or_default()),
        tint: shown_tint(&get_meta(conn, KEY_TINT).unwrap_or_default()),
        created: get_meta(conn, KEY_CREATED).unwrap_or_default(),
        uuid,
        db_path: db.to_path_buf(),
    })
}

/// A store written by Geniuz that has no folder identity yet.
pub(super) fn is_geniuz_store(db: &Path) -> bool {
    open_read_only(db)
        .ok()
        .and_then(|c| get_meta(&c, "product"))
        .map(|p| crate::db::OWN_PRODUCTS.contains(&p.as_str()))
        .unwrap_or(false)
}

/// The table holding a store's memories and its UUID column. Files from before
/// Geniuz 4.0 used other names; they are brought forward by a script, not read here.
pub(super) fn memory_table(conn: &Connection) -> Result<(&'static str, &'static str), String> {
    match conn.prepare("SELECT memory_uuid FROM memories LIMIT 1") {
        Ok(_) => return Ok(("memories", "memory_uuid")),
        // Held by another program, as a folder is while it is moved: nothing is known of
        // its tables.
        Err(rusqlite::Error::SqliteFailure(e, _))
            if matches!(e.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) =>
        {
            return Err("Another program is using it just now. Try again in a moment.".to_string())
        }
        Err(_) => {}
    }
    Err("It has no memory table from Geniuz 4.0 or later.".to_string())
}

/// Every memory ID in a store, normalised for comparing.
pub(super) fn memory_ids(db: &Path) -> Vec<String> {
    try_memory_ids(db).unwrap_or_default()
}

/// The same, or `None` when the store couldn't be read. For the places where "it
/// holds nothing" and "it couldn't be read" must not be taken for each other.
pub(super) fn try_memory_ids(db: &Path) -> Option<Vec<String>> {
    let conn = open_read_only(db).ok()?;
    let (table, column) = memory_table(&conn).ok()?;
    let mut stmt = conn.prepare(&format!("SELECT {} FROM {}", column, table)).ok()?;
    let ids = stmt.query_map([], |r| r.get::<_, String>(0)).ok()?.flatten();
    Some(ids.map(|id| id.to_lowercase()).collect())
}

/// The UUID for a store getting its first identity. It comes from the store's
/// oldest memory, so if a 4.x file was copied to another machine and both copies
/// upgrade, they get the same UUID rather than giving one set of memories two
/// identities. Only an empty store, with nothing to duplicate, gets a random one.
///
/// This is best effort across machines: importing a memory dated earlier into one
/// copy before upgrading changes which is oldest. On one machine, `add` compares
/// the memories themselves.
pub(super) fn identity_for(conn: &Connection) -> Result<String, String> {
    let (table, column) = memory_table(conn)?;
    let sql = format!("SELECT {c} FROM {t} ORDER BY created_at ASC, {c} ASC LIMIT 1", c = column, t = table);
    let oldest: Option<String> = conn
        .query_row(&sql, [], |r| r.get(0))
        .optional()
        .map_err(|e| format!("Couldn't read its memories: {}", e))?;
    let id = match oldest {
        Some(memory) => {
            let name = format!("geniuz.folder:{}", memory.to_lowercase());
            uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, name.as_bytes())
        }
        None => uuid::Uuid::new_v4(),
    };
    Ok(id.to_string().to_uppercase())
}

/// Give a store an identity if it has none. Safe to repeat, and safe beside a
/// running older version, which ignores these rows.
pub(super) fn stamp(db: &Path, name: &str) -> Result<(), String> {
    if read_identity(db).is_some() {
        return Ok(());
    }
    let conn = open_read_write(db)?;
    let uuid = identity_for(&conn).map_err(|e| format!("Couldn't identify {}: {}", db.display(), e))?;
    for (key, value) in [(KEY_UUID, uuid.as_str()), (KEY_NAME, name), (KEY_CREATED, now().as_str())] {
        conn.execute("INSERT OR IGNORE INTO _meta (key, value) VALUES (?1, ?2)", [key, value])
            .map_err(|e| format!("Couldn't update {}: {}", db.display(), e))?;
    }
    Ok(())
}
