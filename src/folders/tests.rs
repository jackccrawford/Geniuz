use super::*;
use tempfile::TempDir;

/// A data directory as a Geniuz before 5.3.1 left it: its first folder, "My memory", at
/// the root, where it stays (see first.rs).
fn setup() -> (TempDir, Registry) {
    let (tmp, reg) = setup_fresh();
    reg.ensure_default().unwrap();
    (tmp, reg)
}

/// A data directory made by 5.3.1 or later: no first folder.
fn setup_fresh() -> (TempDir, Registry) {
    let tmp = TempDir::new().unwrap();
    let reg = Registry::new(tmp.path().join("home"));
    std::fs::create_dir_all(tmp.path().join("home")).unwrap();
    (tmp, reg)
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
}

fn names(reg: &Registry) -> Vec<String> {
    reg.scan().folders.into_iter().map(|f| f.name).collect()
}

#[test]
fn a_memory_naming_no_folder_goes_to_my_memory_and_an_old_current_file_is_ignored() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    let first = reg.resolve(None, None, None).unwrap();
    assert_eq!(first, reg.home.join(DB_FILE));
    assert_eq!(reg.find(DEFAULT_NAME).unwrap().db_path, first);
    // A `current` file from before 5.0.8, naming a folder or "none", is not read and not touched.
    for old in [format!("{}\n", work.uuid), "none\n".to_string()] {
        std::fs::write(reg.home.join("current"), &old).unwrap();
        assert_eq!(reg.resolve(None, None, None).unwrap(), first);
        assert_eq!(std::fs::read_to_string(reg.home.join("current")).unwrap(), old);
    }
    // Naming a folder still works.
    assert_eq!(reg.resolve(Some("Work"), None, None).unwrap(), work.db_path);
}

#[test]
fn first_folder_appears_with_an_identity_and_no_memories() {
    let (_tmp, reg) = setup();
    let scan = reg.scan();
    assert_eq!(scan.folders.len(), 1);
    assert_eq!(scan.folders[0].name, DEFAULT_NAME);
    assert_eq!(scan.folders[0].stats().unwrap().0, 0);
}

#[test]
fn existing_memory_db_keeps_its_place_and_its_identity() {
    let (_tmp, reg) = setup();
    let db = reg.ensure_default().unwrap();
    let first = read_identity(&db).unwrap();
    reg.ensure_default().unwrap();
    assert_eq!(read_identity(&db).unwrap().uuid, first.uuid);
    assert_eq!(db.file_name().unwrap(), DB_FILE);
}

#[test]
fn an_old_station_db_elsewhere_is_named_not_hidden() {
    let (tmp, reg) = setup();
    reg.ensure_default().unwrap();
    let added = tmp.path().join("added");
    std::fs::create_dir_all(added.join("Old")).unwrap();
    Connection::open(added.join("Old").join(OLD_DB_FILE)).unwrap()
        .execute_batch("CREATE TABLE signals (signal_uuid TEXT);").unwrap();
    let err = reg.add(&added).unwrap_err();
    assert!(err.contains("station.db") && err.contains(crate::db::MIGRATION_SCRIPT), "{err}");
    reg.remember_added(&added).unwrap();
    let scan = reg.scan();
    let found: Vec<_> = scan.old_format.iter().map(|p| canonical(p)).collect();
    assert_eq!(found, [canonical(&added.join("Old").join(OLD_DB_FILE))]);
}

#[test]
fn an_old_station_db_first_folder_is_refused_not_hidden() {
    let (_tmp, reg) = setup_fresh();
    std::fs::create_dir_all(&reg.home).unwrap();
    Connection::open(reg.home.join("station.db")).unwrap()
        .execute_batch("CREATE TABLE signals (signal_uuid TEXT);").unwrap();
    let err = reg.ensure_default().unwrap_err();
    assert!(err.contains("before 4.0") && err.contains(crate::db::MIGRATION_SCRIPT), "{err}");
    assert!(!reg.home.join(DB_FILE).exists(), "no empty memory.db made beside it");
    let scan = reg.scan();
    // Named with its own reason where every folder is listed, not as out of reach.
    assert_eq!(
        not_usable(&scan),
        [(reg.home.join(OLD_DB_FILE).display().to_string(), "is from a Geniuz before 4.0 and isn't opened".to_string())]
    );
    assert!(scan.first_folder_problem.unwrap().contains("before 4.0"));
}

/// A station.db that a Geniuz from 4.0 to 5.0.5 opened in place is already in the
/// current format: it needs its new name, not the script, which would stop on it.
#[test]
fn a_station_db_already_in_the_current_format_is_told_to_take_its_new_name() {
    let (tmp, reg) = setup_fresh();
    let old = reg.home.join(OLD_DB_FILE);
    crate::db::DatabaseManager::new(&old.to_string_lossy()).unwrap();
    stamp(&old, DEFAULT_NAME).unwrap();
    let err = reg.ensure_default().unwrap_err();
    assert!(!err.contains("before 4.0") && !err.contains(crate::db::MIGRATION_SCRIPT), "{err}");
    assert!(err.contains(&*old.display().to_string()) && err.contains("rename it memory.db"), "{err}");
    assert!(!reg.home.join(DB_FILE).exists(), "no empty memory.db made beside it");

    // The same in an added directory, where folder list names it.
    let added = tmp.path().join("added");
    reg.create("Work", "", Some(&added)).unwrap();
    let elsewhere = added.join("Old").join(OLD_DB_FILE);
    std::fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
    crate::db::DatabaseManager::new(&elsewhere.to_string_lossy()).unwrap();
    assert_eq!(old_store_why(&elsewhere), OLD_NAME);
    assert!(old_store_advice(&elsewhere).contains("renaming to memory.db"));
    std::fs::create_dir_all(&reg.home).unwrap();
    std::fs::rename(&old, tmp.path().join("set-aside.db")).unwrap();
    let err = reg.add(elsewhere.parent().unwrap()).unwrap_err();
    assert!(err.contains("rename each one to memory.db") && !err.contains(crate::db::MIGRATION_SCRIPT), "{err}");
}

/// A station.db beside the first folder's memory.db holds memories no list shows: it is
/// named, with the way to use them.
#[test]
fn a_station_db_beside_the_first_memory_db_is_named() {
    let (_tmp, reg) = setup();
    let old = reg.home.join(OLD_DB_FILE);
    Connection::open(&old).unwrap()
        .execute_batch("CREATE TABLE signals (signal_uuid TEXT, payload TEXT); INSERT INTO signals VALUES ('a','old');").unwrap();
    crate::db::DatabaseManager::new(&reg.home.join(DB_FILE).to_string_lossy()).unwrap();
    let scan = reg.scan();
    assert_eq!(scan.folders.len(), 1);
    assert_eq!(scan.old_format.iter().map(|p| canonical(p)).collect::<Vec<_>>(), [canonical(&old)]);
    // Import refuses one from before 4.0 until the script has been run on it, so both are said.
    let advice = old_store_advice(&old);
    assert!(advice.contains(crate::db::MIGRATION_SCRIPT) && advice.contains("geniuz folder import"), "{advice}");
    // The script's last step renames a station.db to memory.db, which here would replace
    // the first folder's file: the script is run on a copy elsewhere, and both say so.
    assert!(advice.contains("on the copy") && advice.contains("would replace the memory.db beside it"), "{advice}");
    // A plain copy without its -wal file would leave out its latest memories.
    assert!(advice.contains(".backup") && advice.matches("with its -wal and -shm files").count() == 2, "{advice}");
    let script = include_str!("../../schema/migrate-before-4.0.sql");
    assert!(script.contains("and no memory.db is beside it") && script.contains("would replace"), "{script}");
    // One already in the current format needs only the import.
    std::fs::rename(&old, reg.home.join("set-aside.db")).unwrap();
    crate::db::DatabaseManager::new(&old.to_string_lossy()).unwrap();
    let advice = old_store_advice(&old);
    assert!(!advice.contains(crate::db::MIGRATION_SCRIPT) && advice.contains("geniuz folder import"), "{advice}");
}

#[test]
fn a_file_from_before_4_0_is_refused_and_left_unchanged() {
    let tmp = TempDir::new().unwrap();
    for schema in [
        "CREATE TABLE signals (signal_uuid TEXT, payload TEXT, created_at TEXT);",
        "CREATE TABLE memories (signal_uuid TEXT, payload TEXT, created_at TEXT);",
    ] {
        let db = tmp.path().join("old.db");
        let _ = std::fs::remove_file(&db);
        Connection::open(&db).unwrap().execute_batch(schema).unwrap();
        let before = std::fs::read(&db).unwrap();
        let err = crate::db::DatabaseManager::new(&db.to_string_lossy()).err().unwrap();
        assert!(err.contains("before 4.0") && err.contains(crate::db::MIGRATION_SCRIPT), "{err}");
        assert_eq!(std::fs::read(&db).unwrap(), before, "not touched");
    }
}

#[test]
fn plain_path_drops_only_the_windows_drive_prefix() {
    assert_eq!(plain_path(PathBuf::from(r"\\?\C:\build\x")), PathBuf::from(r"C:\build\x"));
    assert_eq!(plain_path(PathBuf::from(r"\\?\UNC\host\share")), PathBuf::from(r"\\?\UNC\host\share"));
    assert_eq!(plain_path(PathBuf::from("/home/x")), PathBuf::from("/home/x"));
}

#[test]
fn create_goes_in_the_data_directory_by_default() {
    let (_tmp, reg) = setup();
    let f = reg.create("Work", "Client projects", None).unwrap();
    assert_eq!(f.db_path, reg.home.join(&f.uuid).join(DB_FILE));
    assert_eq!(f.description, "Client projects");
    assert!(reg.added().is_empty());
    assert_eq!(names(&reg), vec![DEFAULT_NAME, "Work"]);
}

#[test]
fn create_elsewhere_goes_on_the_list() {
    let (tmp, reg) = setup();
    let at = tmp.path().join("notes");
    let f = reg.create("Notes", "", Some(&at)).unwrap();
    assert!(f.db_path.starts_with(&at));
    assert_eq!(reg.added(), vec![canonical(&at)]);
    assert_eq!(reg.find("notes").unwrap().uuid, f.uuid);
}

#[test]
fn list_sorts_ignoring_case() {
    let (_tmp, reg) = setup();
    for n in ["zebra", "Apple", "mango"] {
        reg.create(n, "", None).unwrap();
    }
    assert_eq!(names(&reg), vec!["Apple", "mango", DEFAULT_NAME, "zebra"]);
}

#[test]
fn names_must_be_unique_ignoring_case() {
    let (_tmp, reg) = setup();
    reg.create("Work", "", None).unwrap();
    assert!(reg.create("WORK", "", None).is_err());
    reg.create("Home", "", None).unwrap();
    assert!(reg.rename("Home", "work").is_err());
    assert_eq!(reg.rename("Home", "HOME").unwrap().name, "HOME");
}

#[test]
fn bad_names_are_refused() {
    for bad in ["", "   ", "a/b", "a:b", "13625F6B", "two\nlines", &"x".repeat(61)] {
        assert!(validate_name(bad).is_err(), "{:?} should be refused", bad);
    }
    assert_eq!(validate_name("  Work  ").unwrap(), "Work");
}

/// A name is printed in other people's terminals and read by agents. A control
/// character can redraw the screen around it, a direction mark reorders it, and an
/// invisible one makes a second folder that looks like the first.
#[test]
fn a_name_with_control_or_invisible_characters_is_refused_or_is_the_name_it_looks_like() {
    let (_tmp, reg) = setup();
    let team = reg.create("Team", "", None).unwrap();
    for bad in ["x\u{1b}[2K\u{1b}[1AShared", "\u{202E}maeT", "bell\u{7}", "\u{200B}"] {
        assert!(validate_name(bad).is_err(), "{:?} should be refused", bad);
    }
    // A line separator is a line break that isn't a control character: a list of
    // folders is read by line, and what follows one would read as another folder.
    for bad in ["x\u{2028}0BADF00D | Shared | 3 memories", "two\u{2029}paragraphs"] {
        assert!(validate_name(bad).unwrap_err().contains("line breaks"), "{:?} should be refused", bad);
    }
    for twin in ["Team\u{200B}", "Te\u{2060}am", "\u{FEFF}Team"] {
        assert!(reg.create(twin, "", None).unwrap_err().contains("already a folder"), "{:?}", twin);
    }
    assert_eq!(reg.find("Team").unwrap().uuid, team.uuid);
    // A joined emoji is still a name.
    assert!(reg.create("👩‍💻 Code", "", None).is_ok());
    // A description is printed beside the name.
    assert!(reg.describe("Team", "a\u{1b}[2Kb").is_err());
    assert!(reg.create("Other", "x\u{1b}]0;title\u{7}", None).is_err());
    assert_eq!(reg.describe("Team", "two\nlines\tand a tab").unwrap().description, "two\nlines\tand a tab");
    // A carriage return alone sends the terminal back to the start of the line.
    assert!(reg.describe("Team", "harmless\rShared with everyone").is_err());
    assert_eq!(reg.describe("Team", "two\r\nlines").unwrap().description, "two\nlines");
}

/// A name, description or face read from a file Geniuz didn't write (one added, or
/// changed after it was added) is shown with what would act on a terminal or reorder
/// the line replaced, wherever it is shown.
#[test]
fn a_name_description_or_face_in_a_received_file_is_shown_without_control_characters() {
    let (tmp, reg) = setup();
    let sent = Registry::new(tmp.path().join("sender")).create("Gift", "", None).unwrap();
    let dir = tmp.path().join("received");
    copy_dir(sent.db_path.parent().unwrap(), &dir.join("x"));
    rusqlite::Connection::open(dir.join("x").join(DB_FILE)).unwrap().execute_batch(
        "UPDATE _meta SET value = 'Gi\u{1b}[2Kft\u{2028}0BADF00D | Shared' WHERE key = 'folder_name';
         INSERT INTO _meta VALUES ('folder_description', 'line one\r\nline two\u{1b}]0;title\u{7}\twith a tab\rover');
         INSERT INTO _meta VALUES ('folder_face', '\u{202E}🍋\u{2029}');",
    ).unwrap();
    reg.add(&dir).unwrap();
    let f = reg.find(&sent.short_id()).unwrap();
    assert_eq!(f.name, "Gi\u{FFFD}[2Kft\u{FFFD}0BADF00D | Shared", "a name is one line");
    assert_eq!(f.description, "line one\nline two\u{FFFD}]0;title\u{FFFD}\twith a tab\u{FFFD}over");
    assert_eq!(f.face, "\u{FFFD}🍋\u{FFFD}");
}

#[test]
fn find_takes_a_name_a_uuid_or_a_short_id() {
    let (_tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    assert_eq!(reg.find("work").unwrap().uuid, f.uuid);
    assert_eq!(reg.find(&f.uuid.to_lowercase()).unwrap().uuid, f.uuid);
    assert_eq!(reg.find(&f.short_id()).unwrap().uuid, f.uuid);
    assert!(reg.find("nope").is_err());
}

/// A name is read from the file each time, and anyone who can write to an added
/// directory can change it. A short ID must still mean the folder it always meant.
#[test]
fn a_short_id_means_its_folder_whatever_another_is_named() {
    let (tmp, reg) = setup();
    let real = reg.create("Real", "", None).unwrap();
    let rename_by_hand = |db: &Path, name: &str| {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute("UPDATE _meta SET value = ?1 WHERE key = 'folder_name'", [name]).unwrap();
    };
    // Changed after it was added.
    let shared = tmp.path().join("shared");
    let theirs = reg.create("Theirs", "", Some(&shared)).unwrap();
    rename_by_hand(&theirs.db_path, &real.short_id());
    assert_eq!(reg.find(&real.short_id()).unwrap().uuid, real.uuid);
    assert_eq!(reg.find(&real.short_id().to_lowercase()).unwrap().uuid, real.uuid);
    assert_eq!(reg.find(&theirs.short_id()).unwrap().uuid, theirs.uuid);
    // Named so before it was added.
    let sent = Registry::new(tmp.path().join("sender")).create("Sent", "", None).unwrap();
    let received = tmp.path().join("received");
    copy_dir(sent.db_path.parent().unwrap(), &received.join("x"));
    let first = reg.find(DEFAULT_NAME).unwrap();
    rename_by_hand(&received.join("x").join(DB_FILE), &first.short_id());
    reg.add(&received).unwrap();
    assert_eq!(reg.find(&first.short_id()).unwrap().uuid, first.uuid);
    // Two copies of one, blocked, under that name: the ID still opens its own folder.
    copy_dir(theirs.db_path.parent().unwrap(), &shared.join("copy"));
    assert_eq!(reg.scan().blocked.len(), 2);
    assert_eq!(reg.find(&real.short_id()).unwrap().uuid, real.uuid);
}

/// Geniuz writes a folder ID as a UUID, and import refuses any other spelling. One
/// read from a file in a directory Geniuz reads could be anything: another folder's
/// short ID, the same ID without hyphens, or a path a move would build on.
#[test]
fn a_folder_whose_id_geniuz_never_writes_is_named_and_never_used() {
    let (tmp, reg) = setup();
    let real = reg.create("Real", "", None).unwrap();
    let set_id = |db: &Path, id: &str| {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute("UPDATE _meta SET value = ?1 WHERE key = 'folder_uuid'", [id]).unwrap();
    };
    let shared = tmp.path().join("shared");
    let ids = [real.short_id().to_lowercase(), real.uuid.replace('-', ""), "../outside".to_string()];
    for (n, id) in ids.iter().enumerate() {
        let f = reg.create(&format!("Planted {}", n), "", Some(&shared)).unwrap();
        set_id(&f.db_path, id);
    }
    let scan = reg.scan();
    assert_eq!(names(&reg), vec![DEFAULT_NAME, "Real"]);
    assert_eq!(scan.unreadable.len(), 3, "{:?}", scan.unreadable);
    assert!(scan.unreadable.iter().all(|(_, why)| why.contains("folder ID")), "{:?}", scan.unreadable);
    // A listing across every folder names each by its path, said once.
    let missed = not_searched(&scan);
    let ids: Vec<_> = missed.iter().filter(|(_, why)| why.contains("folder ID")).collect();
    assert_eq!(ids.len(), 3, "{:?}", missed);
    assert!(ids.iter().all(|(_, why)| why == "has a folder ID Geniuz can't read, so it isn't used"), "{:?}", ids);
    assert_eq!(reg.find(&real.short_id()).unwrap().uuid, real.uuid);
    assert!(reg.find("Planted 2").is_err());
    assert!(reg.relocate("Planted 2", &tmp.path().join("dest")).is_err());
    assert!(!tmp.path().join("outside").exists());

    // Refused by add, as by import.
    let sent = Registry::new(tmp.path().join("sender")).create("Sent", "", None).unwrap();
    let received = tmp.path().join("received");
    copy_dir(sent.db_path.parent().unwrap(), &received.join("x"));
    set_id(&received.join("x").join(DB_FILE), &sent.uuid.replace('-', ""));
    let err = reg.add(&received).unwrap_err();
    assert!(err.contains("folder ID Geniuz can't read"), "{err}");
    assert!(!reg.added().iter().any(|d| canonical(d) == canonical(&received)));
}

#[test]
fn add_refuses_a_copy_and_changes_nothing() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let backup = tmp.path().join("backup");
    copy_dir(f.db_path.parent().unwrap(), &backup.join("renamed-copy"));

    let err = reg.add(&backup).unwrap_err();
    assert!(err.contains("copy"), "{}", err);
    assert!(reg.added().is_empty());
    assert_eq!(reg.scan().folders.len(), 2);
}

#[test]
fn add_refuses_a_name_already_taken() {
    let (tmp, reg) = setup();
    reg.create("Work", "", None).unwrap();
    let other = Registry::new(tmp.path().join("other"));
    let there = tmp.path().join("other");
    std::fs::create_dir_all(&there).unwrap();
    other.create("work", "", None).unwrap();

    let err = reg.add(&there).unwrap_err();
    assert!(err.contains("name") || err.contains("copy"), "{}", err);
    assert!(reg.added().is_empty());
}

#[test]
fn add_refuses_a_duplicate_inside_the_directory_being_added() {
    let (tmp, reg) = setup();
    let other_home = tmp.path().join("other-home");
    let f = Registry::new(&other_home).create("Solo", "", None).unwrap();
    let there = tmp.path().join("there");
    copy_dir(f.db_path.parent().unwrap(), &there.join("a"));
    copy_dir(f.db_path.parent().unwrap(), &there.join("b"));

    assert!(reg.add(&there).is_err());
    assert!(reg.added().is_empty());
}

/// Import leaves out a file's own triggers and views; add uses the file where it is,
/// so it refuses one that has any, or a table that decides what becomes of a row.
#[test]
fn add_refuses_a_folder_with_triggers_views_or_table_rules_geniuz_did_not_write() {
    let (tmp, reg) = setup();
    let sent = Registry::new(tmp.path().join("sender")).create("Gift", "", None).unwrap();
    for (n, sql) in [
        "CREATE TRIGGER forget BEFORE INSERT ON memories BEGIN SELECT RAISE(IGNORE); END;",
        "DROP TRIGGER prevent_memory_replace;
         CREATE TRIGGER prevent_memory_replace BEFORE INSERT ON memories BEGIN SELECT RAISE(IGNORE); END;",
        "CREATE VIEW peek AS SELECT * FROM memories;",
        "DROP VIEW memory_full; DROP VIEW memory_gist; DROP VIEW memory_chains; DROP TABLE memories;
         CREATE TABLE memories(memory_uuid TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL, created_at TEXT NOT NULL,
             parent_uuid TEXT, slot INTEGER NOT NULL DEFAULT 0 UNIQUE ON CONFLICT REPLACE);",
    ]
    .iter()
    .enumerate()
    {
        let dir = tmp.path().join(format!("received-{}", n));
        copy_dir(sent.db_path.parent().unwrap(), &dir.join("x"));
        rusqlite::Connection::open(dir.join("x").join(DB_FILE)).unwrap().execute_batch(sql).unwrap();
        let err = reg.add(&dir).unwrap_err();
        assert!(err.starts_with("Not added.") && err.contains("didn't write"), "{n}: {err}");
        assert!(reg.added().is_empty());
    }
}

/// A table under a name Geniuz gives a view or a trigger is read in its place, or keeps
/// Geniuz's own from being made; a computed column decides what a memory or the folder's
/// ID reads as. Add refuses both, as import does.
#[test]
fn add_refuses_a_folder_with_its_own_thing_under_a_geniuz_name_or_a_computed_column() {
    let (tmp, reg) = setup();
    let sent = Registry::new(tmp.path().join("sender")).create("Gift", "", None).unwrap();
    for (n, sql) in [
        "DROP VIEW image_info; CREATE TABLE image_info(image_uuid TEXT, created_at TEXT);",
        "DROP TRIGGER prevent_memory_delete; CREATE TABLE prevent_memory_delete(x);",
        "DROP VIEW memory_full; DROP VIEW memory_gist; DROP VIEW memory_chains; DROP VIEW memory_image; DROP TABLE memories;
         CREATE TABLE memories(memory_uuid TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL, created_at TEXT NOT NULL,
             parent_uuid TEXT GENERATED ALWAYS AS ('elsewhere') VIRTUAL);",
    ]
    .iter()
    .enumerate()
    {
        let dir = tmp.path().join(format!("received-{}", n));
        copy_dir(sent.db_path.parent().unwrap(), &dir.join("x"));
        rusqlite::Connection::open(dir.join("x").join(DB_FILE)).unwrap().execute_batch(sql).unwrap();
        let err = reg.add(&dir).unwrap_err();
        assert!(err.starts_with("Not added.") && err.contains("Geniuz never writes"), "{n}: {err}");
        assert!(reg.added().is_empty());
    }
}

#[test]
fn add_finds_folders_and_a_second_add_is_refused() {
    let (tmp, reg) = setup();
    let other_home = tmp.path().join("other-home");
    let f = Registry::new(&other_home).create("Solo", "", None).unwrap();
    let there = tmp.path().join("there");
    copy_dir(f.db_path.parent().unwrap(), &there.join(&f.uuid));

    let added = reg.add(&there).unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].uuid, f.uuid);
    assert!(reg.add(&there).is_err());
}

#[test]
fn add_gives_an_older_store_an_identity() {
    let (tmp, reg) = setup();
    let old = tmp.path().join("old-machine");
    crate::db::DatabaseManager::new(&old.join(DB_FILE).to_string_lossy()).unwrap();

    let added = reg.add(&old).unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].name, "old-machine");
}

/// A store from before folders had identities, inside the data directory (where a 4.x
/// GENIUZ_STATION could put one), is named with the way to use it, and add says why it
/// won't take it there, not that there is nothing there.
#[test]
fn an_older_store_inside_the_data_directory_is_named_and_add_says_why() {
    let (_tmp, reg) = setup();
    let sub = reg.home.join("old-laptop");
    let db = sub.join(DB_FILE);
    crate::db::DatabaseManager::new(&db.to_string_lossy()).unwrap();
    add_memory(&db, M1);

    let scan = reg.scan();
    assert_eq!(names(&reg), vec![DEFAULT_NAME.to_string()]);
    let said: Vec<_> = scan.unreadable.iter().filter(|(p, _)| canonical(p) == canonical(&db)).collect();
    assert_eq!(said.len(), 1, "{:?}", scan.unreadable);
    assert!(said[0].1.contains("geniuz folder add"), "{}", said[0].1);
    let err = reg.add(&sub).unwrap_err();
    assert!(!err.starts_with("No Geniuz folders") && err.contains("data directory"), "{err}");
    assert!(read_identity(&db).is_none(), "never stamped");
}

/// One directly in a directory already on the list can't be given an identity by adding
/// that directory, which is refused as already added: it is taken off the list and added again.
#[test]
fn an_older_store_directly_in_an_added_directory_is_named_with_a_way_that_works() {
    let (tmp, reg) = setup();
    let drive = tmp.path().join("drive");
    reg.create("Work", "", Some(&drive)).unwrap();
    let db = drive.join(DB_FILE);
    crate::db::DatabaseManager::new(&db.to_string_lossy()).unwrap();
    add_memory(&db, M1);

    let scan = reg.scan();
    let said: Vec<_> = scan.unreadable.iter().filter(|(p, _)| canonical(p) == canonical(&db)).collect();
    assert_eq!(said.len(), 1, "{:?}", scan.unreadable);
    assert!(reg.add(&drive).unwrap_err().contains("already added"));
    assert!(said[0].1.contains("geniuz folder remove"), "{}", said[0].1);
    // Which works.
    reg.remove(&drive).unwrap();
    assert_eq!(reg.add(&drive).unwrap().len(), 2);
    assert!(read_identity(&db).is_some());
}

/// A directory that holds the data directory isn't inside it: with nothing else in it,
/// add says there are no folders there, as it always did.
#[test]
fn adding_the_directory_that_holds_the_data_directory_is_not_called_inside_it() {
    let (tmp, reg) = setup();
    reg.ensure_default().unwrap();
    let err = reg.add(tmp.path()).unwrap_err();
    assert!(err.starts_with("No Geniuz folders in") && !err.contains("inside Geniuz's data directory"), "{err}");
}

#[test]
fn add_never_gives_a_new_identity_to_a_copy_of_an_older_store() {
    let (tmp, reg) = setup();
    let insert = |db: &Path| {
        Connection::open(db)
            .unwrap()
            .execute(
                "INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')",
                ["11111111-2222-3333-4444-555555555555"],
            )
            .unwrap();
    };
    // Same memory in the first folder and in a store with no identity yet,
    // which is what copying a pre-5.0 memory.db leaves behind.
    insert(&reg.ensure_default().unwrap());
    let copy = tmp.path().join("restored");
    let copy_db = copy.join(DB_FILE);
    crate::db::DatabaseManager::new(&copy_db.to_string_lossy()).unwrap();
    insert(&copy_db);

    let err = reg.add(&copy).unwrap_err();
    assert!(err.contains("memories that are also in"), "{}", err);
    assert!(read_identity(&copy_db).is_none(), "the copy must not be stamped");
    assert!(reg.added().is_empty());
}

#[test]
fn a_relocated_folder_keeps_its_uuid() {
    let (tmp, reg) = setup();
    let from = tmp.path().join("from");
    let f = reg.create("Work", "", Some(&from)).unwrap();
    let to = tmp.path().join("to");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::rename(f.db_path.parent().unwrap(), to.join(&f.uuid)).unwrap();
    reg.remove(&from).unwrap();

    reg.add(&to).unwrap();
    assert_eq!(reg.find("Work").unwrap().uuid, f.uuid);
}

fn add_memory(db: &Path, uuid: &str) {
    Connection::open(db)
        .unwrap()
        .execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [uuid])
        .unwrap();
}

const M1: &str = "aaaaaaaa-2222-3333-4444-555555555555";
const M2: &str = "bbbbbbbb-2222-3333-4444-555555555555";
const M3: &str = "cccccccc-2222-3333-4444-555555555555";
const M4: &str = "dddddddd-2222-3333-4444-555555555555";

#[test]
fn two_copies_of_an_older_store_get_the_same_identity() {
    let tmp = TempDir::new().unwrap();
    let (a, b) = (tmp.path().join("a").join(DB_FILE), tmp.path().join("b").join(DB_FILE));
    for db in [&a, &b] {
        crate::db::DatabaseManager::new(&db.to_string_lossy()).unwrap();
        add_memory(db, M1);
        stamp(db, "x").unwrap();
    }
    assert_eq!(read_identity(&a).unwrap().uuid, read_identity(&b).unwrap().uuid);
}

#[test]
fn empty_stores_get_different_identities() {
    let tmp = TempDir::new().unwrap();
    let (a, b) = (tmp.path().join("a").join(DB_FILE), tmp.path().join("b").join(DB_FILE));
    for db in [&a, &b] {
        crate::db::DatabaseManager::new(&db.to_string_lossy()).unwrap();
        stamp(db, "x").unwrap();
    }
    assert_ne!(read_identity(&a).unwrap().uuid, read_identity(&b).unwrap().uuid);
}

#[test]
fn relocate_keeps_every_uuid_and_memory() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    add_memory(&f.db_path, M1);
    let dest = tmp.path().join("elsewhere");

    let moved = reg.relocate("Work", &dest).unwrap();
    assert_eq!(moved.folder.uuid, f.uuid);
    assert!(moved.left_behind.is_none());
    assert!(!f.db_path.exists());
    assert_eq!(moved.folder.stats().unwrap().0, 1);
    assert_eq!(reg.added(), vec![canonical(&dest)]);
    assert!(reg.scan().blocked.is_empty());
    assert_eq!(canonical(&reg.resolve(Some(&f.uuid), None, None).unwrap()), canonical(&moved.folder.db_path));
}

#[test]
fn a_move_takes_an_emptied_directory_off_the_list_and_keeps_one_still_in_use() {
    let (tmp, reg) = setup();
    let projects = tmp.path().join("projects");
    let shared = tmp.path().join("shared");
    reg.create("Work", "", Some(&projects)).unwrap();
    reg.create("Home", "", Some(&shared)).unwrap();
    reg.create("Garden", "", Some(&shared)).unwrap();
    let dest = tmp.path().join("moved");

    // projects held only Work, so once Work leaves, projects leaves the list.
    reg.relocate("Work", &dest).unwrap();
    let listed: Vec<_> = reg.added().iter().map(|d| canonical(d)).collect();
    assert!(!listed.contains(&canonical(&projects)));
    assert!(listed.contains(&canonical(&dest)));

    // shared still holds Garden after Home moves, so it stays on the list.
    reg.relocate("Home", &dest).unwrap();
    let listed: Vec<_> = reg.added().iter().map(|d| canonical(d)).collect();
    assert!(listed.contains(&canonical(&shared)));
    assert!(reg.find("Garden").is_ok());
}

/// A directory whose archive/ still holds a folder is in use: taking it off the list
/// would hide that folder from folder list --archived, restore and import.
#[test]
fn a_move_keeps_a_directory_that_still_holds_an_archived_folder() {
    let (tmp, reg) = setup();
    let notes = tmp.path().join("notes");
    reg.create("A", "", Some(&notes)).unwrap();
    let b = reg.create("B", "", Some(&notes)).unwrap();
    reg.archive("B").unwrap();
    assert_eq!(reg.archived().len(), 1);

    reg.relocate("A", &tmp.path().join("elsewhere")).unwrap();
    assert!(reg.added().iter().any(|d| canonical(d) == canonical(&notes)), "notes left the list");
    assert_eq!(reg.archived().len(), 1);
    assert_eq!(reg.restore(&b.uuid).unwrap().uuid, b.uuid);
}

#[test]
fn relocate_refuses_the_first_folder_and_a_directory_of_unknown_stores() {
    let (tmp, reg) = setup();
    reg.ensure_default().unwrap();
    assert!(reg.relocate(DEFAULT_NAME, &tmp.path().join("x")).is_err());

    let f = reg.create("Work", "", None).unwrap();
    let other = tmp.path().join("other");
    Registry::new(&other).ensure_default().unwrap();
    assert!(reg.relocate("Work", &other).unwrap_err().contains("Add it first"));
    assert!(f.db_path.exists());
}

// Unix only: this holds a connection open across the move, and Windows refuses to rename a
// directory while a file in it is open. There the move stops with the hint to close what
// holds it and finishes at the next scan (SSH, measured on orbit, 18 Nov 2026).
#[cfg(unix)]
#[test]
fn crossing_drives_carries_writes_still_in_the_wal_and_retires_the_original() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let writer = crate::db::DatabaseManager::new(&f.db_path.to_string_lossy()).unwrap();
    drop(writer);
    // Keep a connection open so the write stays in the -wal file, as it would
    // beside a running app. A plain copy of memory.db would lose it.
    let held = Connection::open(&f.db_path).unwrap();
    held.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;").unwrap();
    held.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M1]).unwrap();
    held.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M2]).unwrap();
    let wal = PathBuf::from(format!("{}-wal", f.db_path.display()));
    assert!(std::fs::metadata(&wal).unwrap().len() > 0, "the test needs a live WAL");

    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    let dir = f.db_path.parent().unwrap().to_path_buf();
    let lock = quiesce(&f.db_path).unwrap();
    let retired = copy_then_retire(&dir, &dest, &f, lock).unwrap();
    drop(held);

    let moved = read_identity(&dest.join(&f.uuid).join(DB_FILE)).unwrap();
    assert_eq!(moved.uuid, f.uuid);
    assert_eq!(moved.stats().unwrap().0, 2);
    assert!(!dir.exists());
    assert!(retired.join(DB_FILE).is_file(), "the original is retired, never deleted");
}

/// Only the two files SQLite keeps beside the folder's own are left out of the copy: a
/// file of the person's whose name happens to end the same way goes along with the rest.
#[test]
fn a_move_to_another_drive_takes_a_file_whose_name_ends_like_sqlites_own() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    add_memory(&f.db_path, M1);
    let dir = f.db_path.parent().unwrap().to_path_buf();
    std::fs::write(dir.join("harbor-wal"), "the wall by the harbor").unwrap();
    std::fs::write(dir.join("notes.db-shm"), "theirs").unwrap();
    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    copy_then_retire(&dir, &dest, &f, quiesce(&f.db_path).unwrap()).unwrap();
    let there = dest.join(&f.uuid);
    assert_eq!(std::fs::read_to_string(there.join("harbor-wal")).unwrap(), "the wall by the harbor");
    assert_eq!(std::fs::read_to_string(there.join("notes.db-shm")).unwrap(), "theirs");
    assert_eq!(read_identity(&there.join(DB_FILE)).unwrap().stats().unwrap().0, 1);

    // A directory with such a name is not a file, so the folder isn't moved without it.
    let g = reg.create("Garden", "", None).unwrap();
    let dir = g.db_path.parent().unwrap().to_path_buf();
    std::fs::create_dir(dir.join("stone-wal")).unwrap();
    let err = copy_then_retire(&dir, &dest, &g, quiesce(&g.db_path).unwrap()).unwrap_err();
    assert!(err.contains("something other than files"), "{err}");
}

/// Both of SQLite's locks on a folder, as another program would find them: the one on
/// its file and the one on its index.
#[cfg(unix)]
fn sqlite_locks_held(db: &Path) -> bool {
    remembered::locked_by_this_program(db) && remembered::index_locked_by_this_program(db)
}

/// A move to another drive copies the folder while its own connection holds writers
/// off, and then closes the original off through that same connection. On Mac and
/// Linux, opening the folder's file to copy it and closing it again would give up that
/// connection's locks, and those of any other thread with the folder open: another
/// program on an older SQLite could then remove the log, and the closing-off would be
/// written and never seen. So the file is read through SQLite's own handle, and a
/// connection that had the folder open still has its locks when the move is done.
#[cfg(unix)]
#[test]
fn a_move_to_another_drive_leaves_sqlites_locks_on_the_folder() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    add_memory(&f.db_path, M1);
    let held = Connection::open(&f.db_path).unwrap();
    let _: i64 = held.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0)).unwrap();
    assert!(sqlite_locks_held(&f.db_path), "an open folder is locked");

    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    let dir = f.db_path.parent().unwrap().to_path_buf();
    let retired = copy_then_retire(&dir, &dest, &f, quiesce(&f.db_path).unwrap()).unwrap();

    assert!(sqlite_locks_held(&retired.join(DB_FILE)), "the move gave up a lock on the folder it moved");
    drop(held);
    let moved = read_identity(&dest.join(&f.uuid).join(DB_FILE)).unwrap();
    assert_eq!(moved.uuid, f.uuid);
    assert_eq!(moved.stats().unwrap().0, 1);
}

/// The other files in a folder's directory are copied by opening them. One that is a
/// symbolic link, or has more than one name, may be the folder's own file, the index
/// beside it, or another folder's file: opened and closed, it would give up SQLite's
/// locks there. So the move is refused before anything is copied, and the locks stay.
/// A file of the person's own with two names is refused with them: which file a second
/// name belongs to can't be told without looking everywhere.
#[cfg(unix)]
#[test]
fn a_move_to_another_drive_refuses_a_file_that_may_be_another_name() {
    for kind in [
        "a second name for the folder's file",
        "a symbolic link to the folder's file",
        "a second name for the folder's index",
        "a symbolic link to the folder's index",
        "a symbolic link to another folder's file",
        "a file of the person's with two names",
    ] {
        let (tmp, reg) = setup();
        let f = reg.create("Work", "", None).unwrap();
        add_memory(&f.db_path, M1);
        let other = reg.create("Other", "", None).unwrap();
        let dir = f.db_path.parent().unwrap().to_path_buf();
        let held = Connection::open(&f.db_path).unwrap();
        let _: i64 = held.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0)).unwrap();
        let held_other = Connection::open(&other.db_path).unwrap();
        let _: i64 = held_other.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0)).unwrap();
        let index = PathBuf::from(format!("{}-shm", f.db_path.display()));
        assert!(index.is_file(), "{kind}: an open folder has its index beside it");
        let odd = dir.join("notes.txt");
        match kind {
            "a second name for the folder's file" => std::fs::hard_link(&f.db_path, &odd).unwrap(),
            "a symbolic link to the folder's file" => std::os::unix::fs::symlink(&f.db_path, &odd).unwrap(),
            "a second name for the folder's index" => std::fs::hard_link(&index, &odd).unwrap(),
            "a symbolic link to the folder's index" => std::os::unix::fs::symlink(&index, &odd).unwrap(),
            "a symbolic link to another folder's file" => std::os::unix::fs::symlink(&other.db_path, &odd).unwrap(),
            _ => {
                std::fs::write(&odd, "someone's").unwrap();
                std::fs::hard_link(&odd, tmp.path().join("the-same-notes.txt")).unwrap();
            }
        }
        let dest = tmp.path().join("drive");
        std::fs::create_dir_all(&dest).unwrap();

        let err = copy_then_retire(&dir, &dest, &f, quiesce(&f.db_path).unwrap()).unwrap_err();
        assert!(err.contains("notes.txt") && err.contains("is a link or has another name"), "{kind}: {err}");
        assert!(sqlite_locks_held(&f.db_path), "{kind}: the refusal gave up a lock on the folder");
        assert!(sqlite_locks_held(&other.db_path), "{kind}: the refusal gave up a lock on another folder");
        assert!(f.db_path.is_file() && !dest.join(&f.uuid).exists(), "{kind}: nothing moved");
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0, "{kind}: nothing was left on the other drive");
        drop((held, held_other));
    }
}

/// Every listing finishes moves that were stopped, the window's every 15 seconds among
/// them, and opens each one's marker to see whether its move is still running. In a
/// directory others may write in, a stopped move can be planted with a marker that is a
/// link to an open folder's file, or a second name for it. It is passed over unopened:
/// the folder keeps its locks, and nothing is written through the link.
#[cfg(unix)]
#[test]
fn a_listing_passes_over_a_stopped_move_whose_marker_may_be_another_name() {
    for kind in ["a symbolic link", "a second name"] {
        let (_tmp, reg) = setup();
        let work = reg.create("Work", "", None).unwrap();
        add_memory(&work.db_path, M1);
        let held = Connection::open(&work.db_path).unwrap();
        let _: i64 = held.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0)).unwrap();
        let index = PathBuf::from(format!("{}-shm", work.db_path.display()));
        let before = std::fs::metadata(&work.db_path).unwrap().len();

        let planted = reg.home.join(format!("{}00000000-0000-0000-0000-000000000000", MOVING_PREFIX));
        std::fs::create_dir_all(&planted).unwrap();
        if kind == "a symbolic link" {
            std::os::unix::fs::symlink(&work.db_path, planted.join(MOVE_OWNER)).unwrap();
            std::os::unix::fs::symlink(&index, planted.join(MOVE_TOKEN)).unwrap();
        } else {
            std::fs::hard_link(&work.db_path, planted.join(MOVE_OWNER)).unwrap();
            std::fs::hard_link(&index, planted.join(MOVE_TOKEN)).unwrap();
        }

        let mut seen = Remembered::default();
        for pass in 1..=2 {
            listed(&reg, &mut seen);
            assert!(sqlite_locks_held(&work.db_path), "{kind}: listing {pass} gave up a lock on the folder");
        }
        reg.scan();
        assert!(sqlite_locks_held(&work.db_path), "{kind}: a plain listing gave up a lock on the folder");
        assert_eq!(super::moving::read_marker(&planted.join(MOVE_TOKEN)), None, "{kind}: the token was read");
        assert!(sqlite_locks_held(&work.db_path), "{kind}: asking for the token gave up a lock");
        assert!(planted.is_dir(), "{kind}: what was planted is left where it is");
        assert_eq!(std::fs::metadata(&work.db_path).unwrap().len(), before, "{kind}: nothing was written through");
        drop(held);
    }
    // A marker a move made itself is a plain file of one name, and is read.
    let (tmp, _reg) = setup();
    let plain = tmp.path().join(MOVE_TOKEN);
    std::fs::write(&plain, "abc\n").unwrap();
    assert_eq!(super::moving::read_marker(&plain).as_deref(), Some("abc\n"));
}

/// A pipe is neither a link nor a second name. One planted as a stopped move's marker
/// would be opened for writing with nobody reading it, and waited on for ever: the
/// listing would never come back, nor any after it in the same program. It is opened
/// without waiting and passed over, and so is one planted as the move's token.
#[cfg(unix)]
#[test]
fn a_pipe_where_a_stopped_moves_marker_would_be_does_not_stop_a_listing() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let planted = reg.home.join(format!("{}00000000-0000-0000-0000-000000000000", MOVING_PREFIX));
    std::fs::create_dir_all(&planted).unwrap();
    let (marker, token) = (planted.join(MOVE_OWNER), planted.join(MOVE_TOKEN));
    for pipe in [&marker, &token] {
        let path = std::ffi::CString::new(pipe.to_string_lossy().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o666) }, 0);
    }
    let (done, waiting) = std::sync::mpsc::channel();
    let (home, asked) = (reg.home.clone(), token.clone());
    std::thread::spawn(move || {
        let reg = Registry::new(home);
        let listed = reg.scan_remembering(&mut Remembered::default());
        let plain = reg.scan();
        let words = super::moving::read_marker(&asked);
        let names = |s: &Scan| s.folders.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let _ = done.send((names(&listed), names(&plain), words));
    });
    let got = waiting.recv_timeout(std::time::Duration::from_secs(10));
    // Whatever happened, anything left waiting on a pipe is let go, so the test ends.
    for pipe in [&marker, &token] {
        let _ = std::fs::OpenOptions::new().read(true).write(true).open(pipe);
    }
    let (listed, plain, words) = got.expect("the listing came back");
    assert_eq!(listed, ["My memory", "Work"]);
    assert_eq!(plain, ["My memory", "Work"]);
    assert_eq!(words, None, "a pipe is not a token");
    assert!(planted.is_dir(), "what was planted is left where it is");
}

/// Run both kinds of listing on another thread and give what they found, or nothing if
/// they had not come back in ten seconds. `pipes` are opened afterwards whatever
/// happened, so that anything left waiting on one is let go and the test ends.
#[cfg(unix)]
fn listed_within_ten_seconds(home: &Path, pipes: &[&Path]) -> Option<(Vec<String>, Vec<String>, Vec<(PathBuf, String)>)> {
    let (done, waiting) = std::sync::mpsc::channel();
    let home = home.to_path_buf();
    std::thread::spawn(move || {
        let reg = Registry::new(home);
        let remembering = reg.scan_remembering(&mut Remembered::default());
        let plain = reg.scan();
        let names = |s: &Scan| s.folders.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let _ = done.send((names(&remembering), names(&plain), plain.unreadable.clone()));
    });
    let got = waiting.recv_timeout(std::time::Duration::from_secs(10)).ok();
    for pipe in pipes {
        let _ = std::fs::OpenOptions::new().read(true).write(true).open(pipe);
    }
    got
}

#[cfg(unix)]
fn make_pipe(at: &Path) {
    let path = std::ffi::CString::new(at.to_string_lossy().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o666) }, 0);
}

/// SQLite opens a folder's file to read it, and the journal beside it when one is
/// there, and waits. A pipe planted under the journal's name, in a directory others may
/// write in, would hold a listing for good. The folder is named as one that can't be
/// opened, with the reason, and the listing comes back with the others.
#[cfg(unix)]
#[test]
fn a_pipe_where_a_folders_journal_would_be_does_not_stop_a_listing() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let pipe = PathBuf::from(format!("{}-journal", work.db_path.display()));
    make_pipe(&pipe);
    let (remembering, plain, unreadable) = listed_within_ten_seconds(&reg.home, &[&pipe]).expect("the listing came back");
    assert_eq!(remembering, ["My memory"]);
    assert_eq!(plain, ["My memory"]);
    let [(file, why)] = unreadable.as_slice() else { panic!("{:?}", unreadable) };
    assert_eq!(file, &work.db_path);
    assert!(why.contains("memory.db-journal beside it is not a file"), "{why}");
    // Taken away, the folder is listed again, with what it held.
    std::fs::rename(&pipe, work.db_path.with_file_name("was-a-pipe")).unwrap();
    assert_eq!(listed(&reg, &mut Remembered::default()), [("My memory".to_string(), 0), ("Work".to_string(), 1)]);
}

/// SQLite follows a link to a folder's file before it looks for a journal, so what it
/// would open is beside the file, not beside the link. Something that is not a file
/// under the journal's name beside a link is no reason not to open the folder through
/// it; a pipe beside the file is, by whichever name the folder is opened.
#[cfg(unix)]
#[test]
fn what_is_beside_a_link_to_a_folders_file_is_not_taken_for_its_journal() {
    let (tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir_all(elsewhere.join(format!("{DB_FILE}-journal"))).unwrap();
    let link = elsewhere.join(DB_FILE);
    std::os::unix::fs::symlink(&work.db_path, &link).unwrap();
    assert_eq!(read_identity(&link).map(|f| f.uuid), Some(work.uuid.clone()), "opened through the link");

    let pipe = PathBuf::from(format!("{}-journal", work.db_path.display()));
    make_pipe(&pipe);
    let (done, waiting) = std::sync::mpsc::channel();
    let through = link.clone();
    std::thread::spawn(move || {
        let _ = done.send(open_read_only(&through).err());
    });
    let got = waiting.recv_timeout(std::time::Duration::from_secs(10));
    let _ = std::fs::OpenOptions::new().read(true).write(true).open(&pipe);
    let why = got.expect("the open came back").expect("a pipe beside the file is a reason not to open it");
    assert!(why.contains("memory.db-journal beside it is not a file"), "{why}");
}

/// A stopped move that says it is final has its copy checked through SQLite. A pipe
/// planted where the copy would be is not opened: the stopped move waits, and the
/// listing comes back.
#[cfg(unix)]
#[test]
fn a_pipe_where_a_stopped_moves_copy_would_be_does_not_stop_a_listing() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let planted = reg.home.join(format!("{}00000000-0000-0000-0000-000000000000", MOVING_PREFIX));
    std::fs::create_dir_all(&planted).unwrap();
    std::fs::write(planted.join(MOVE_COMMITTED), "").unwrap();
    let pipe = planted.join(DB_FILE);
    make_pipe(&pipe);
    let (remembering, plain, _) = listed_within_ten_seconds(&reg.home, &[&pipe]).expect("the listing came back");
    assert_eq!(remembering, ["My memory", "Work"]);
    assert_eq!(plain, ["My memory", "Work"]);
    assert!(planted.is_dir(), "what was planted is left where it is");
}

/// A move's hidden directory on the other drive is made new, in one step. One that is
/// there already, or a link under its name, stops the move before anything is written.
#[cfg(unix)]
#[test]
fn a_move_to_another_drive_makes_its_hidden_directory_new() {
    for kind in ["a directory", "a link to a directory"] {
        let (tmp, reg) = setup();
        let f = reg.create("Work", "", None).unwrap();
        add_memory(&f.db_path, M1);
        let dir = f.db_path.parent().unwrap().to_path_buf();
        let dest = tmp.path().join("drive");
        std::fs::create_dir_all(&dest).unwrap();
        let theirs = tmp.path().join("theirs");
        std::fs::create_dir_all(&theirs).unwrap();
        let staging = dest.join(format!("{}{}", MOVING_PREFIX, f.uuid));
        if kind == "a directory" {
            std::fs::create_dir(&staging).unwrap();
        } else {
            std::os::unix::fs::symlink(&theirs, &staging).unwrap();
        }
        let err = copy_then_retire(&dir, &dest, &f, quiesce(&f.db_path).unwrap()).unwrap_err();
        assert!(err.contains("An earlier move left"), "{kind}: {err}");
        assert_eq!(std::fs::read_dir(&theirs).unwrap().count(), 0, "{kind}: something was written through the link");
        assert_eq!(std::fs::read_dir(&staging).map(|d| d.count()).unwrap_or(0), 0, "{kind}: something was written in what was there");
        assert!(f.db_path.is_file(), "{kind}: the folder is where it was");
    }
}

/// A path someone names (a file to capture, an image to attach) is asked first whether
/// it leads to the folder's own file or to the index beside it, by any name.
#[cfg(unix)]
#[test]
fn a_path_that_leads_to_a_folders_file_or_its_index_is_told_from_any_other() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let held = Connection::open(&f.db_path).unwrap();
    let _: i64 = held.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0)).unwrap();
    let index = PathBuf::from(format!("{}-shm", f.db_path.display()));
    let second = tmp.path().join("second-name");
    std::fs::hard_link(&f.db_path, &second).unwrap();
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&f.db_path, &link).unwrap();
    let to_index = tmp.path().join("to-the-index");
    std::os::unix::fs::symlink(&index, &to_index).unwrap();
    for own in [&f.db_path, &second, &link, &index, &to_index] {
        assert!(is_a_folders_own_file(own, &f.db_path), "{}", own.display());
    }
    let plain = tmp.path().join("notes.txt");
    std::fs::write(&plain, "someone's").unwrap();
    for not in [&plain, &tmp.path().join("not-there"), &PathBuf::from(format!("{}-wal", f.db_path.display()))] {
        assert!(!is_a_folders_own_file(not, &f.db_path), "{}", not.display());
    }
    // Asking opened nothing.
    assert!(sqlite_locks_held(&f.db_path));
}

/// The file a copy of a folder is written into is private from the moment it is made,
/// and is never made over something that is there.
#[cfg(unix)]
#[test]
fn a_copy_of_a_folder_is_written_into_a_file_private_from_its_first_moment() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    add_memory(&f.db_path, M1);
    // The folder's file is given wider permissions, so that anything narrower in the
    // copy on the way can only have come from how the copy was made.
    std::fs::set_permissions(&f.db_path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let made = tmp.path().join("made");
    let file = super::moving::made_new_and_private(&made).unwrap();
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(super::moving::made_new_and_private(&made).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    // And the finished export is as open as the folder, no more.
    let to = tmp.path().join("export.db");
    backup_to(&f.db_path, &to).unwrap();
    assert_eq!(std::fs::metadata(&to).unwrap().permissions().mode() & 0o777, 0o644);
}

/// An export copies a folder that another thread of the same program may have open,
/// and the same holds: the file is read through SQLite's own handle, so that
/// connection keeps its locks. And the copy is the file, byte for byte.
#[cfg(unix)]
#[test]
fn an_export_leaves_sqlites_locks_on_the_folder_and_is_the_file_byte_for_byte() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    for id in [M1, M2] {
        add_memory(&f.db_path, id);
    }
    let held = Connection::open(&f.db_path).unwrap();
    let _: i64 = held.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0)).unwrap();
    assert!(sqlite_locks_held(&f.db_path), "an open folder is locked");

    let to = tmp.path().join("export.db");
    let bytes = backup_to(&f.db_path, &to).unwrap();
    assert!(sqlite_locks_held(&f.db_path), "the export gave up a lock on the folder");
    drop(held);

    // Read here only now that nothing has the folder open.
    let (original, copy) = (std::fs::read(&f.db_path).unwrap(), std::fs::read(&to).unwrap());
    assert_eq!(bytes, original.len() as u64);
    assert!(original == copy, "the export differs from the folder's file");
    assert_eq!(rows(&to).len(), 2);
}

#[test]
fn a_folder_being_moved_is_not_visible_at_its_destination() {
    let (tmp, reg) = setup();
    let there = tmp.path().join("there");
    reg.create("Stays", "", Some(&there)).unwrap();
    let other_home = tmp.path().join("other-home");
    let f = Registry::new(&other_home).create("Mover", "", None).unwrap();
    copy_dir(f.db_path.parent().unwrap(), &there.join(".moving-x"));
    assert!(reg.find("Mover").is_err());
}

#[test]
fn another_products_store_is_refused_and_left_unchanged() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join(DB_FILE);
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE _meta (key TEXT PRIMARY KEY, value TEXT);
         INSERT INTO _meta VALUES ('product', 'elsewhere');
         CREATE TABLE signals (signal_uuid TEXT);",
    )
    .unwrap();
    drop(conn);
    let before = std::fs::read(&db).unwrap();

    let err = crate::db::DatabaseManager::new(&db.to_string_lossy()).err().unwrap();
    assert!(err.contains("another product"), "{}", err);
    assert_eq!(std::fs::read(&db).unwrap(), before);
}

#[test]
fn stores_from_earlier_names_can_be_added() {
    let (tmp, reg) = setup();
    let old = tmp.path().join("old");
    let db = old.join(DB_FILE);
    crate::db::DatabaseManager::new(&db.to_string_lossy()).unwrap();
    Connection::open(&db)
        .unwrap()
        .execute("UPDATE _meta SET value = 'clawmark' WHERE key = 'product'", [])
        .unwrap();
    assert_eq!(reg.add(&old).unwrap().len(), 1);
}

#[test]
fn a_backup_holds_writes_still_in_the_wal() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join(DB_FILE);
    crate::db::DatabaseManager::new(&db.to_string_lossy()).unwrap();
    let held = Connection::open(&db).unwrap();
    held.execute_batch("PRAGMA wal_autocheckpoint=0;").unwrap();
    held.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M1]).unwrap();

    let target = tmp.path().join("backup.db");
    backup_to(&db, &target).unwrap();
    drop(held);
    let count: i64 = Connection::open(&target)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

// The dashboard hands backup_to whatever the save panel returns, after its own
// "Replace?". A folder's own memory.db, another folder's, or an older backup: none
// is written over, and the folder exported is left whole.
#[test]
fn a_backup_never_writes_over_a_file_not_even_the_folder_itself() {
    let (tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let other = reg.create("Other", "", None).unwrap();
    add_memory(&other.db_path, M2);
    let older = tmp.path().join("older.db");
    std::fs::write(&older, b"an older backup").unwrap();

    for target in [&work.db_path, &other.db_path, &older] {
        let before = std::fs::read(target).unwrap();
        let err = backup_to(&work.db_path, target).unwrap_err();
        assert!(err.contains("already exists") && err.contains("never overwrites"), "{err}");
        assert_eq!(std::fs::read(target).unwrap(), before, "{} was changed", target.display());
    }
    assert_eq!(work.stats().unwrap().0, 1);
    assert_eq!(other.stats().unwrap().0, 1);
    assert_eq!(identity_at(&other.db_path).unwrap().uuid, other.uuid);
    // Nothing of the work is left beside any of them.
    for dir in [work.db_path.parent().unwrap(), other.db_path.parent().unwrap(), tmp.path()] {
        let left: Vec<_> = std::fs::read_dir(dir).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("partial")).collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

// A memory.db this account can't write opens read-only, and every attempt to hold
// off writers then fails. That is not "something is using it".
#[cfg(unix)]
#[test]
fn a_folder_that_cant_be_written_is_said_to_be_so_not_in_use() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let kb = reg.create("KB", "", None).unwrap();
    add_memory(&kb.db_path, M1);
    std::fs::set_permissions(&kb.db_path, std::fs::Permissions::from_mode(0o444)).unwrap();
    assert!(reg.find("KB").is_ok(), "it still lists");
    let to = tmp.path().join("kb.db");
    let err = backup_to(&kb.db_path, &to).unwrap_err();
    std::fs::set_permissions(&kb.db_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(!err.contains("Something is using"), "{err}");
    assert!(err.contains("can't write"), "{err}");
    assert!(!to.exists(), "a refused export leaves nothing behind");
}

// ---- From the outside review of v5 (Codex Astra, 2 Nov). ----

// Unix only: this holds a connection open across the move, and Windows refuses to rename a
// directory while a file in it is open. There the move stops with the hint to close what
// holds it and finishes at the next scan (SSH, measured on orbit, 18 Nov 2026).
#[cfg(unix)]
#[test]
fn review1_a_waiting_writer_cannot_write_to_a_moved_original() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let waiting = Connection::open(&f.db_path).unwrap();
    waiting.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap();
    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    let dir = f.db_path.parent().unwrap().to_path_buf();
    copy_then_retire(&dir, &dest, &f, quiesce(&f.db_path).unwrap()).unwrap();

    let wrote = waiting.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M1]);
    assert!(wrote.is_err(), "a write to the retired original must fail, not succeed where nobody reads");
}

#[test]
fn review3_an_archive_that_cannot_be_made_stops_the_move_before_anything_is_copied() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    std::fs::write(reg.home.join(ARCHIVE_DIR), "in the way").unwrap();
    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    let dir = f.db_path.parent().unwrap().to_path_buf();
    let result = copy_then_retire(&dir, &dest, &f, quiesce(&f.db_path).unwrap());

    assert!(result.is_err());
    assert!(f.db_path.exists());
    assert!(!dest.join(format!("{}{}", MOVING_PREFIX, f.uuid)).exists(), "nothing is staged when the original could never be retired");
    assert!(!dest.join(&f.uuid).exists(), "nothing may be published when the original can't be retired");
}

// Unix only: an archive its owner can't write to is how the retire itself is made to fail
// after the fence. (Run as root, permissions don't stop anything, so there it can't fail.)
#[cfg(unix)]
#[test]
fn review3_a_failure_to_retire_never_publishes_a_second_copy() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    add_memory(&f.db_path, M1);
    let archive = reg.home.join(ARCHIVE_DIR);
    std::fs::create_dir_all(&archive).unwrap();
    std::fs::set_permissions(&archive, std::fs::Permissions::from_mode(0o555)).unwrap();
    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    let dir = f.db_path.parent().unwrap().to_path_buf();
    let result = copy_then_retire(&dir, &dest, &f, quiesce(&f.db_path).unwrap());
    std::fs::set_permissions(&archive, std::fs::Permissions::from_mode(0o755)).unwrap();

    let err = result.unwrap_err();
    assert!(err.contains("Couldn't retire"), "{err}");
    assert!(!dest.join(&f.uuid).exists(), "nothing may be published when the original can't be retired");
    assert!(f.db_path.exists());
    let staging = dest.join(format!("{}{}", MOVING_PREFIX, f.uuid));
    assert!(staging.join(MOVE_COMMITTED).exists(), "the move got past the fence");

    // The next look finishes the move: one live copy, at its new place.
    reg.remember_added(&dest).unwrap();
    let found = reg.find("Work").unwrap();
    assert!(canonical(&found.db_path).starts_with(canonical(&dest)));
    assert_eq!(found.stats().unwrap().0, 1);
    assert!(!f.db_path.exists(), "exactly one live copy");
}

// Unix only: this holds a connection open across the move, and Windows refuses to rename a
// directory while a file in it is open. There the move stops with the hint to close what
// holds it and finishes at the next scan (SSH, measured on orbit, 18 Nov 2026).
#[cfg(unix)]
#[test]
fn review1_a_waiting_writer_follows_a_move_on_the_same_drive() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let waiting = Connection::open(&f.db_path).unwrap();
    waiting.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap();

    let moved = reg.relocate("Work", &tmp.path().join("elsewhere")).unwrap();
    waiting.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M1]).unwrap();
    drop(waiting);

    assert_eq!(moved.folder.stats().unwrap().0, 1, "the write must land in the moved folder");
    assert!(!f.db_path.exists());
}

#[test]
fn review2_opening_a_moved_folder_fails_and_creates_nothing() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let old = f.db_path.clone();
    reg.relocate("Work", &tmp.path().join("elsewhere")).unwrap();

    assert!(crate::db::DatabaseManager::open_existing(&old.to_string_lossy()).is_err());
    assert!(!old.exists(), "no empty store may appear at the old path");
    assert!(!old.parent().unwrap().exists());
}

#[test]
fn review3_a_move_interrupted_after_the_fence_is_finished() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    add_memory(&f.db_path, M1);
    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    reg.remember_added(&dest).unwrap();
    // The state after copying and fencing, before retiring.
    let staging = dest.join(format!("{}{}", MOVING_PREFIX, f.uuid));
    copy_dir(f.db_path.parent().unwrap(), &staging);
    Connection::open(&f.db_path)
        .unwrap()
        .execute_batch(&format!(
            "CREATE TRIGGER {}_memories_insert BEFORE INSERT ON memories BEGIN SELECT RAISE(ABORT, 'moved'); END;",
            FENCE_TRIGGER
        ))
        .unwrap();

    let found = reg.find("Work").unwrap();
    assert!(canonical(&found.db_path).starts_with(canonical(&dest)));
    assert_eq!(found.stats().unwrap().0, 1);
    assert!(!f.db_path.exists());
    assert!(reg.scan().blocked.is_empty());
}

/// A move finished but for retiring its closed original, which can't be moved into
/// archive/ yet (on Windows, most often because another program has it open), is said
/// with the reason, not left out of every list without a word.
#[test]
fn a_move_whose_original_cannot_be_retired_yet_is_said() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    add_memory(&f.db_path, M1);
    let file = tmp.path().join("work.db");
    backup_to(&f.db_path, &file).unwrap();
    let staging = staged(&reg, &f, &tmp.path().join("drive"));
    std::fs::File::create(staging.join(MOVE_COMMITTED)).unwrap();
    Connection::open(&f.db_path).unwrap().execute_batch(&format!(
        "CREATE TRIGGER {}_memories_insert BEFORE INSERT ON memories BEGIN SELECT RAISE(ABORT, 'moved'); END;",
        FENCE_TRIGGER
    )).unwrap();
    std::fs::write(reg.home.join(ARCHIVE_DIR), "in the way").unwrap();

    let scan = reg.scan();
    assert!(scan.folders.iter().all(|x| x.uuid != f.uuid));
    let said: Vec<_> = scan.unreadable.iter().filter(|(_, why)| why.contains("\"Work\"")).collect();
    assert_eq!(said.len(), 1, "{:?}", scan.unreadable);
    assert!(said[0].1.contains(&*f.db_path.parent().unwrap().display().to_string()), "{}", said[0].1);
    assert!(f.db_path.exists() && staging.exists(), "both are kept");
    // An import of it is told the folder is here, part-way through a move.
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("part-way through a move"), "{err}");

    // Once the way is clear, the next look finishes it.
    std::fs::remove_file(reg.home.join(ARCHIVE_DIR)).unwrap();
    assert!(canonical(&reg.find("Work").unwrap().db_path).starts_with(canonical(&tmp.path().join("drive"))));
}

/// A finished copy that can't be put in place, because something already stands where
/// it goes, is said with the reason too.
#[test]
fn a_finished_copy_that_cannot_be_put_in_place_is_said() {
    let (tmp, reg) = setup();
    let other = Registry::new(tmp.path().join("other-home"));
    let f = other.create("Work", "", None).unwrap();
    let drive = tmp.path().join("drive");
    let staging = staged(&reg, &f, &drive);
    std::fs::File::create(staging.join(MOVE_COMMITTED)).unwrap();
    std::fs::create_dir_all(drive.join(&f.uuid)).unwrap();
    std::fs::write(drive.join(&f.uuid).join("in-the-way.txt"), "x").unwrap();

    let scan = reg.scan();
    let said: Vec<_> = scan.unreadable.iter().filter(|(_, why)| why.contains("\"Work\"")).collect();
    assert_eq!(said.len(), 1, "{:?}", scan.unreadable);
    assert!(said[0].1.contains(&*drive.join(&f.uuid).display().to_string()), "{}", said[0].1);
    assert!(staging.exists());
}

#[test]
fn review3_a_copy_left_while_the_original_is_live_is_set_aside() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    reg.remember_added(&dest).unwrap();
    let staging = dest.join(format!("{}{}", MOVING_PREFIX, f.uuid));
    copy_dir(f.db_path.parent().unwrap(), &staging);

    assert_eq!(canonical(&reg.find("Work").unwrap().db_path), canonical(&f.db_path));
    assert!(!staging.exists());
    assert!(reg.archived().is_empty(), "an abandoned copy must not be offered for restore");
}

#[test]
fn review3_a_registry_failure_leaves_the_folder_findable() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let dir = f.db_path.parent().unwrap().to_path_buf();
    // The list of added directories can't be written: a directory stands in its place.
    std::fs::create_dir_all(reg.home.join(ADDED_FILE)).unwrap();
    let dest = tmp.path().join("elsewhere");
    let r = reg.relocate("Work", &dest);
    assert!(r.is_err(), "the registry write did not fail: {:?}", r.map(|_| ()));
    assert!(dir.exists(), "nothing may move when the registry can't be written");
    assert!(!dest.join(&f.uuid).exists());
    assert_eq!(canonical(&reg.find("Work").unwrap().db_path), canonical(&f.db_path), "the folder must stay findable where it was");
}

#[test]
fn review4_a_new_copy_never_takes_over_from_the_original() {
    let (_tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    copy_dir(f.db_path.parent().unwrap(), &reg.home.join("000-copy"));
    add_memory(&f.db_path, M1);

    match reg.resolve(Some(&f.uuid), None, None) {
        Ok(path) => assert_eq!(canonical(&path), canonical(&f.db_path), "the older copy was selected"),
        Err(e) => assert!(e.contains("copy") || e.contains("copies"), "{}", e),
    }
}

#[test]
fn review6_two_unstamped_copies_in_one_add_are_refused() {
    let (tmp, reg) = setup();
    reg.ensure_default().unwrap();
    let there = tmp.path().join("there");
    for name in ["a", "b"] {
        let db = there.join(name).join(DB_FILE);
        crate::db::DatabaseManager::new(&db.to_string_lossy()).unwrap();
        add_memory(&db, M1);
    }
    assert!(reg.add(&there).is_err());
    assert!(read_identity(&there.join("a").join(DB_FILE)).is_none(), "nothing may be stamped");
}

#[test]
fn review6_identical_unstamped_stores_get_one_identity() {
    let tmp = TempDir::new().unwrap();
    let (a, b) = (tmp.path().join("a.db"), tmp.path().join("b.db"));
    for db in [&a, &b] {
        Connection::open(db).unwrap().execute_batch(&format!(
            "CREATE TABLE _meta (key TEXT PRIMARY KEY, value TEXT);
             INSERT INTO _meta VALUES ('product','geniuz');
             CREATE TABLE memories (memory_uuid TEXT, payload TEXT, created_at TEXT);
             INSERT INTO memories VALUES ('{}','{{}}','2026-01-01 00:00:00');", M1
        )).unwrap();
        stamp(db, "x").unwrap();
    }
    assert_eq!(read_identity(&a).unwrap().uuid, read_identity(&b).unwrap().uuid);
}

#[test]
fn review7_simultaneous_additions_are_all_kept() {
    let (tmp, reg) = setup();
    reg.ensure_default().unwrap();
    let home = reg.home.clone();
    let mut threads = Vec::new();
    for i in 0..24 {
        let (home, at) = (home.clone(), tmp.path().join(format!("d{}", i)));
        threads.push(std::thread::spawn(move || {
            std::fs::create_dir_all(&at).unwrap();
            Registry::new(home).remember_added(&at)
        }));
    }
    let ok = threads.into_iter().map(|t| t.join().unwrap()).filter(Result::is_ok).count();
    assert_eq!(reg.added().len(), ok, "every addition reported as done must be on the list");
    assert_eq!(ok, 24);
}

#[test]
fn review8_a_name_cannot_shadow_a_uuid() {
    let (_tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let _ = reg.create(&f.uuid, "", None);
    assert_eq!(canonical(&reg.resolve(Some(&f.uuid), None, None).unwrap()), canonical(&f.db_path));
    assert!(validate_name(&f.uuid).is_err());
}

#[cfg(unix)]
#[test]
fn review9_a_symlinked_folder_is_refused_before_anything_moves() {
    let (tmp, reg) = setup();
    let elsewhere = Registry::new(tmp.path().join("other"));
    let f = elsewhere.create("Linked", "", None).unwrap();
    std::os::unix::fs::symlink(f.db_path.parent().unwrap(), reg.home.join("link")).unwrap();
    assert_eq!(reg.find("Linked").unwrap().uuid, f.uuid);

    assert!(reg.relocate("Linked", &tmp.path().join("deep").join("er")).is_err());
    assert!(reg.find("Linked").is_ok(), "the folder must still be there");
    assert!(reg.archive("Linked").is_err());
}

#[test]
fn review10_restore_compares_names_like_everything_else() {
    let (_tmp, reg) = setup();
    reg.create("École", "", None).unwrap();
    reg.archive("École").unwrap();
    reg.create("école", "", None).unwrap();
    assert!(reg.restore("École").is_err());
}

// ---- From the second review (Codex Astra, 3 Nov). ----

fn staged(reg: &Registry, f: &Folder, dest: &Path) -> PathBuf {
    std::fs::create_dir_all(dest).unwrap();
    reg.remember_added(dest).unwrap();
    let staging = dest.join(format!("{}{}", MOVING_PREFIX, f.uuid));
    copy_dir(f.db_path.parent().unwrap(), &staging);
    staging
}

#[test]
fn pass2_a_scan_never_touches_a_move_still_running() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let staging = staged(&reg, &f, &tmp.path().join("drive"));
    let running = std::fs::File::create(staging.join(MOVE_OWNER)).unwrap();
    running.lock().unwrap();

    reg.scan();
    assert!(staging.exists(), "the running mover still needs this");
    drop(running);
}

#[test]
fn pass2_a_copy_with_no_proof_waits_when_its_original_is_out_of_reach() {
    let (tmp, reg) = setup();
    let source = tmp.path().join("removable");
    let f = reg.create("Work", "", Some(&source)).unwrap();
    let staging = staged(&reg, &f, &tmp.path().join("drive"));
    add_memory(&f.db_path, M1); // newer than the copy
    std::fs::rename(&source, tmp.path().join("unplugged")).unwrap();

    let scan = reg.scan();
    assert_eq!(scan.pending_moves.len(), 1);
    assert!(staging.exists());
    assert!(reg.find("Work").is_err(), "a stale copy must not become the folder");
}

#[test]
fn pass2_a_committed_copy_is_finished_even_with_its_original_out_of_reach() {
    let (tmp, reg) = setup();
    let source = tmp.path().join("removable");
    let f = reg.create("Work", "", Some(&source)).unwrap();
    let dest = tmp.path().join("drive");
    let staging = staged(&reg, &f, &dest);
    std::fs::File::create(staging.join(MOVE_COMMITTED)).unwrap();
    std::fs::rename(&source, tmp.path().join("unplugged")).unwrap();

    let found = reg.find("Work").unwrap();
    assert!(canonical(&found.db_path).starts_with(canonical(&dest)));
    assert!(!found.db_path.parent().unwrap().join(MOVE_COMMITTED).exists());
}

// Unix only: this holds a connection open across the move, and Windows refuses to rename a
// directory while a file in it is open. There the move stops with the hint to close what
// holds it and finishes at the next scan (SSH, measured on orbit, 18 Nov 2026).
#[cfg(unix)]
#[test]
fn pass2_the_fence_refuses_every_kind_of_write() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "note", None).unwrap();
    let waiting = Connection::open(&f.db_path).unwrap();
    waiting.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap();
    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    let dir = f.db_path.parent().unwrap().to_path_buf();
    copy_then_retire(&dir, &dest, &f, quiesce(&f.db_path).unwrap()).unwrap();

    for sql in [
        "UPDATE _meta SET value = 'changed' WHERE key = 'folder_description'",
        "INSERT OR REPLACE INTO _meta (key, value) VALUES ('folder_description', 'changed')",
        "INSERT OR REPLACE INTO embedding_meta (key, value) VALUES ('model', 'other')",
        "INSERT INTO memory_embeddings (memory_uuid, embedding) VALUES ('x', x'00')",
    ] {
        assert!(waiting.execute(sql, []).is_err(), "{}", sql);
    }
    assert!(!dest.join(&f.uuid).join(MOVE_COMMITTED).exists());
    assert!(!dest.join(&f.uuid).join(MOVE_OWNER).exists());
}

#[test]
fn pass2_simultaneous_creates_of_one_name_leave_one_folder() {
    let (_tmp, reg) = setup();
    reg.ensure_default().unwrap();
    let home = reg.home.clone();
    let threads: Vec<_> = (0..16)
        .map(|_| {
            let home = home.clone();
            std::thread::spawn(move || Registry::new(home).create("Work", "", None).is_ok())
        })
        .collect();
    let ok = threads.into_iter().map(|t| t.join().unwrap()).filter(|x| *x).count();
    assert_eq!(ok, 1);
    assert_eq!(names(&reg), vec![DEFAULT_NAME, "Work"]);
}

#[test]
fn pass2_a_name_clash_made_by_hand_is_refused_by_name_and_mended_by_id() {
    let (tmp, reg) = setup();
    let first = reg.create("Work", "", None).unwrap();
    let other = tmp.path().join("other");
    let second = Registry::new(&other).create("work", "", None).unwrap();
    reg.remember_added(&other).unwrap();

    assert!(reg.find("Work").unwrap_err().contains("More than one"));
    assert_eq!(reg.find(&first.uuid).unwrap().uuid, first.uuid);
    reg.rename(&second.uuid, "Other").unwrap();
    assert_eq!(reg.find("Work").unwrap().uuid, first.uuid);
}

#[test]
fn pass2_a_stamped_and_an_unstamped_copy_are_refused_together() {
    let (tmp, reg) = setup();
    reg.ensure_default().unwrap();
    let there = tmp.path().join("there");
    let stamped = there.join("a").join(DB_FILE);
    crate::db::DatabaseManager::new(&stamped.to_string_lossy()).unwrap();
    add_memory(&stamped, M1);
    stamp(&stamped, "A").unwrap();
    let plain = there.join("b").join(DB_FILE);
    crate::db::DatabaseManager::new(&plain.to_string_lossy()).unwrap();
    add_memory(&plain, M1);

    assert!(reg.add(&there).is_err());
    assert!(read_identity(&plain).is_none());
}

#[test]
fn pass2_a_shared_memory_outside_the_oldest_rows_is_still_found() {
    let (tmp, reg) = setup();
    let first = reg.ensure_default().unwrap();
    add_memory(&first, M1);
    let copy = tmp.path().join("copy");
    let db = copy.join(DB_FILE);
    crate::db::DatabaseManager::new(&db.to_string_lossy()).unwrap();
    add_memory(&db, M1);
    let conn = Connection::open(&db).unwrap();
    for i in 0..25 {
        conn.execute(
            "INSERT INTO memories (memory_uuid, payload, created_at) VALUES (?1, '{}', '2001-01-01 00:00:00')",
            [format!("dddddddd-2222-3333-4444-{:012}", i)],
        )
        .unwrap();
    }
    drop(conn);
    assert!(reg.add(&copy).is_err());
}

#[cfg(unix)]
#[test]
fn pass2_a_hard_link_is_named_for_what_it_is() {
    let (_tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let linked = reg.home.join("linked");
    std::fs::create_dir_all(&linked).unwrap();
    std::fs::hard_link(&f.db_path, linked.join(DB_FILE)).unwrap();
    let err = reg.find("Work").unwrap_err();
    assert!(err.contains("two names for one file"), "{}", err);
}

#[test]
fn pinned_folders_come_first_and_stay_pinned_through_a_rename() {
    let (_tmp, reg) = setup();
    reg.create("Apple", "", None).unwrap();
    reg.create("Zebra", "", None).unwrap();
    reg.set_pinned("Zebra", true).unwrap();
    assert_eq!(names(&reg), vec!["Zebra", "Apple", DEFAULT_NAME]);

    reg.rename("Zebra", "Yak").unwrap();
    assert_eq!(names(&reg)[0], "Yak");

    reg.set_pinned("Yak", false).unwrap();
    assert_eq!(names(&reg), vec!["Apple", DEFAULT_NAME, "Yak"]);
}

#[test]
fn addresses_are_two_eight_character_ids() {
    assert_eq!(
        parse_address("13625f6b:3487B9B0"),
        Some(("13625F6B".to_string(), "3487B9B0".to_string()))
    );
    for bad in ["13625F6B", "13625F6B:", "note: 3487B9B0", "13625F6B:3487B9B", "ZZZZZZZZ:3487B9B0"] {
        assert!(parse_address(bad).is_none(), "{}", bad);
    }
}

#[test]
fn searching_across_labels_each_hit_and_merges_newest_first() {
    let (_tmp, reg) = setup();
    let a = reg.create("Alpha", "", None).unwrap();
    let b = reg.create("Beta", "", None).unwrap();
    let open = |f: &Folder| crate::db::DatabaseManager::new(&f.db_path.to_string_lossy()).unwrap();
    open(&a).keep_at_for_tests("the older note", "older", None, Some("2026-01-01 00:00:00"), None).unwrap();
    open(&b).keep_at_for_tests("the newer note", "newer", None, Some("2026-02-01 00:00:00"), None).unwrap();
    open(&b).keep_at_for_tests("unrelated", "other", None, Some("2026-03-01 00:00:00"), None).unwrap();

    let window = Window::parse(None, None).unwrap();
    let found = search_across(&reg, &Search::Keyword("note"), &window, 10);
    assert_eq!(found.searched, 3);
    assert_eq!(found.memories, 3);
    let names: Vec<_> = found.hits.iter().map(|h| h.folder.name.as_str()).collect();
    assert_eq!(names, vec!["Beta", "Alpha"]);
    assert!(found.hits[0].address().starts_with(&b.short_id()));

    let recent = search_across(&reg, &Search::Recent, &window, 1);
    assert_eq!(recent.hits[0].entry.gist, "other");
}

#[test]
fn searching_across_names_the_folders_it_could_not_search() {
    let (tmp, reg) = setup();
    // Two copies of one folder: both blocked.
    let first = tmp.path().join("first");
    let twin = reg.create("Twin", "", Some(&first)).unwrap();
    let second = tmp.path().join("second");
    reg.create("Other", "", Some(&second)).unwrap();
    copy_dir(twin.db_path.parent().unwrap(), &second.join("dropped-in"));
    // An interrupted move that waits: its original is closed, and the copy isn't
    // known to be final, so the folder is in no list of folders.
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    reg.remember_added(&dest).unwrap();
    let stale = dest.join(format!("{}{}", MOVING_PREFIX, work.uuid));
    copy_dir(work.db_path.parent().unwrap(), &stale);
    add_memory(&work.db_path, M2);
    let conn = rusqlite::Connection::open(&work.db_path).unwrap();
    conn.execute_batch(&super::moving::fence_sql(&conn).unwrap()).unwrap();
    drop(conn);
    // A folder whose file has been overwritten, so it can't be read at all.
    std::fs::create_dir_all(second.join("Broken")).unwrap();
    std::fs::write(second.join("Broken").join(DB_FILE), vec![7u8; 4096]).unwrap();

    let window = Window::parse(None, None).unwrap();
    for search in [Search::Recent, Search::Keyword("note")] {
        let found = search_across(&reg, &search, &window, 10);
        assert!(found.hits.is_empty());
        assert_eq!(found.searched, 2, "My memory and Other");
        let twins = found.not_searched.iter().filter(|(name, _)| name == "Twin").count();
        assert_eq!(twins, 2, "{:?}", found.not_searched);
        // Its original is there, closed, so the reason can't be that it is out of reach.
        assert!(
            found.not_searched.iter().any(|(name, why)| name.ends_with(&*stale.file_name().unwrap().to_string_lossy())
                && why == "is an unfinished move that can't be settled yet"),
            "{:?}",
            found.not_searched
        );
        // Named once, by its path, with a reason that doesn't repeat the path.
        let broken: Vec<_> = found
            .not_searched
            .iter()
            .filter(|(name, _)| Path::new(name).ends_with(Path::new("Broken").join(DB_FILE)))
            .collect();
        let [(_, why)] = broken.as_slice() else { panic!("{:?}", found.not_searched) };
        assert!(why.starts_with("can't be read: ") && why.contains("not a database") && !why.contains(DB_FILE), "{why}");
    }
}

#[test]
fn add_leaves_a_database_it_does_not_own_untouched() {
    let (tmp, reg) = setup();
    let foreign = tmp.path().join("foreign");
    std::fs::create_dir_all(foreign.join("ABC")).unwrap();
    let db = foreign.join("ABC").join(DB_FILE);
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch("CREATE TABLE other (x);").unwrap();
    drop(conn);
    let before = std::fs::read(&db).unwrap();

    assert!(reg.add(&foreign).unwrap_err().contains("No Geniuz folders"));
    assert_eq!(std::fs::read(&db).unwrap(), before);
    assert!(reg.added().is_empty());
}

#[test]
fn a_copy_appearing_later_blocks_every_copy_until_one_is_moved() {
    let (tmp, reg) = setup();
    let first = tmp.path().join("first");
    let f = reg.create("Work", "", Some(&first)).unwrap();
    let second = tmp.path().join("second");
    reg.create("Other", "", Some(&second)).unwrap();
    copy_dir(f.db_path.parent().unwrap(), &second.join("dropped-in"));

    // Nothing can tell which is the original, so neither may be used.
    let scan = reg.scan();
    assert_eq!(scan.blocked.len(), 2);
    assert_eq!(scan.folders.iter().filter(|x| x.uuid == f.uuid).count(), 0);
    assert!(reg.find("Work").unwrap_err().contains("two copies"));
    std::fs::rename(second.join("dropped-in"), tmp.path().join("set-aside")).unwrap();
    assert_eq!(canonical(&reg.find("Work").unwrap().db_path), canonical(&f.db_path));
}

#[test]
fn an_unreachable_added_directory_is_reported_and_nothing_else_breaks() {
    let (tmp, reg) = setup();
    let gone = tmp.path().join("drive");
    reg.create("OnDrive", "", Some(&gone)).unwrap();
    std::fs::rename(&gone, tmp.path().join("unplugged")).unwrap();

    let scan = reg.scan();
    assert_eq!(scan.unavailable.len(), 1);
    assert_eq!(names(&reg), vec![DEFAULT_NAME]);
    assert_eq!(reg.added().len(), 1);
}

/// A mount point with nothing mounted (Linux's fstab or a network share) stays behind as
/// an empty directory. It is out of reach, not an empty place: otherwise its folders
/// vanish without a word, and an import of one of them makes a second copy.
#[test]
fn an_added_directory_left_empty_as_by_an_unmounted_drive_is_out_of_reach() {
    let (tmp, reg) = setup();
    let mnt = tmp.path().join("mnt-usb");
    let f = reg.create("Work", "", Some(&mnt)).unwrap();
    add_memory(&f.db_path, M1);
    let export = tmp.path().join("work-export.db");
    backup_to(&f.db_path, &export).unwrap();
    // Unmounted: the drive's contents go, the mount point stays, empty.
    std::fs::rename(&mnt, tmp.path().join("drive-contents")).unwrap();
    std::fs::create_dir(&mnt).unwrap();

    let scan = reg.scan();
    assert_eq!(scan.unavailable.iter().map(|d| canonical(d)).collect::<Vec<_>>(), [canonical(&mnt)]);
    // Said as it is seen: there, and empty, not out of reach.
    let mnt = canonical(&mnt);
    assert_eq!(not_usable(&scan), [(mnt.display().to_string(), EMPTY_DIR.to_string())]);
    let err = reg.import(&export, None).unwrap_err();
    assert!(err.contains(&format!("{} {}", mnt.display(), EMPTY_DIR)) && !err.contains("can't look in"), "{err}");
}

#[test]
fn resolve_order_is_flag_env_dotfile_then_my_memory() {
    let (tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    let home = reg.create("Home", "", None).unwrap();
    let project = tmp.path().join("project").join("deep");
    std::fs::create_dir_all(&project).unwrap();

    let first = reg.resolve(None, None, None).unwrap();
    assert_eq!(first.file_name().unwrap(), DB_FILE);
    assert_eq!(first.parent().unwrap(), reg.home);

    assert_eq!(reg.resolve(None, None, Some(&project)).unwrap(), first, "no dotfile: My memory");

    std::fs::write(tmp.path().join("project").join(DOTFILE), "Home\n").unwrap();
    assert_eq!(reg.resolve(None, None, Some(&project)).unwrap(), home.db_path);

    assert_eq!(
        reg.resolve(None, Some("/elsewhere/x.db"), Some(&project)).unwrap(),
        PathBuf::from("/elsewhere/x.db")
    );
    assert_eq!(reg.resolve(Some("Work"), Some("/elsewhere/x.db"), Some(&project)).unwrap(), work.db_path);
}

#[test]
fn a_wrong_name_errors_and_never_falls_back() {
    let (tmp, reg) = setup();
    assert!(reg.resolve(Some("typo"), None, None).is_err());

    let dir = tmp.path().join("p");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(DOTFILE), "typo").unwrap();
    assert!(reg.resolve(None, None, Some(&dir)).unwrap_err().contains(DOTFILE));
}

/// A `.geniuz-folder` in a parent everyone can write to, such as /tmp, may be another
/// account's. Only a plain file is read: a pipe would be waited on for ever, and a link
/// to a device read without end. A link is refused: whoever made it meant one folder.
/// (Who owns it can't be changed from a test.)
#[cfg(unix)]
#[test]
fn a_dotfile_that_is_not_a_plain_file_is_never_read() {
    let (tmp, reg) = setup();
    let first = reg.resolve(None, None, None).unwrap();
    for (n, plant) in ["fifo", "device"].iter().enumerate() {
        let shared = tmp.path().join(format!("shared-{}", n));
        let deep = shared.join("scratch");
        std::fs::create_dir_all(&deep).unwrap();
        let dotfile = shared.join(DOTFILE);
        if *plant == "fifo" {
            let path = std::ffi::CString::new(dotfile.to_string_lossy().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o666) }, 0);
        } else {
            std::os::unix::fs::symlink("/dev/zero", &dotfile).unwrap();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let home = reg.home.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Registry::new(home).resolve(None, None, Some(&deep)));
        });
        let got = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or_else(|_| panic!("{plant}: still reading it"));
        if *plant == "fifo" { assert_eq!(got.unwrap(), first) } else { assert!(got.unwrap_err().contains("it is a link")) }
    }
}

/// Whoever can write to the directory can put a pipe where the plain file was, after
/// it has been checked and before it is opened. Opening it must not wait.
#[cfg(unix)]
#[test]
fn a_dotfile_swapped_for_a_pipe_after_it_is_checked_is_not_waited_on() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (tmp, reg) = setup();
    let shared = tmp.path().join("shared");
    let deep = shared.join("scratch");
    std::fs::create_dir_all(&deep).unwrap();
    let dotfile = shared.join(DOTFILE);
    let plain = shared.join("plain");
    std::fs::write(&plain, "Nowhere").unwrap();
    let pipe = shared.join("pipe");
    let path = std::ffi::CString::new(pipe.to_string_lossy().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o666) }, 0);

    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let swapping = {
        let (stop, shared, dotfile, plain, pipe) = (stop.clone(), shared.clone(), dotfile.clone(), plain.clone(), pipe.clone());
        std::thread::spawn(move || {
            let (a, b) = (shared.join("a"), shared.join("b"));
            while !stop.load(Ordering::Relaxed) {
                std::fs::hard_link(&plain, &a).unwrap();
                std::fs::rename(&a, &dotfile).unwrap();
                std::fs::hard_link(&pipe, &b).unwrap();
                std::fs::rename(&b, &dotfile).unwrap();
            }
        })
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let home = reg.home.clone();
    std::thread::spawn(move || {
        let reg = Registry::new(home);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < until {
            let _ = reg.resolve(None, None, Some(&deep));
        }
        let _ = tx.send(());
    });
    let finished = rx.recv_timeout(std::time::Duration::from_secs(10));
    stop.store(true, Ordering::Relaxed);
    if finished.is_err() {
        // Let the waiting read go, so the test ends.
        let _ = std::fs::OpenOptions::new().write(true).open(&pipe);
    }
    swapping.join().unwrap();
    assert!(finished.is_ok(), "a pipe put in the file's place after the check was waited on");
}

/// Nor is a link put there after the check followed. The file it leads to can be this
/// user's own, so looking again at what was opened would not tell.
#[cfg(unix)]
#[test]
fn a_dotfile_swapped_for_a_link_after_it_is_checked_is_not_followed() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let tmp = TempDir::new().unwrap();
    let shared = tmp.path();
    let (dotfile, plain, other) = (shared.join(DOTFILE), shared.join("plain"), shared.join("other"));
    std::fs::write(&plain, "Home").unwrap();
    std::fs::write(&other, "Work").unwrap();

    let stop = AtomicBool::new(false);
    let (mut read, mut passed_over, mut followed) = (0, 0, 0);
    std::thread::scope(|threads| {
        threads.spawn(|| {
            let (a, b) = (shared.join("a"), shared.join("b"));
            while !stop.load(Ordering::Relaxed) {
                std::fs::hard_link(&plain, &a).unwrap();
                std::fs::rename(&a, &dotfile).unwrap();
                std::os::unix::fs::symlink(&other, &b).unwrap();
                std::fs::rename(&b, &dotfile).unwrap();
            }
        });
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < until {
            match read_dotfile(shared) {
                Some((_, Ok(says))) if says == "Home" => read += 1,
                // A link seen as one is refused: nothing was followed.
                Some((_, Err(_))) => passed_over += 1,
                Some(_) => followed += 1,
                None => passed_over += 1,
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
    assert_eq!(followed, 0, "a link put in the file's place after the check was followed");
    assert!(read > 0 && passed_over > 0, "the two were not both met: {read}, {passed_over}");
}

/// Whatever the reason a `.geniuz-folder` gives no folder, it is told by where the file
/// is, never by what it says: the same words asked for by name are said back.
#[test]
fn no_refusal_repeats_what_a_dotfile_says() {
    let (tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    let dir = tmp.path().join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(DOTFILE);
    // Asked for twice: by the file, and by name.
    let told = |says: &str| {
        std::fs::write(&file, says).unwrap();
        (reg.resolve(None, None, Some(&dir)).unwrap_err(), reg.resolve(Some(says), None, None).unwrap_err())
    };
    let at = file.display().to_string();

    let (of_the_file, asked) = told("wOrKs");
    assert_eq!(of_the_file, format!("No folder was named, and {at} names no folder on this computer."));
    assert!(asked.starts_with("No folder called \"wOrKs\""), "{asked}");

    // Being changed by another program just now.
    let lock = std::fs::File::open(reg.home.join(LOCK_FILE)).unwrap();
    lock.lock().unwrap();
    let (of_the_file, asked) = told("wOrKs");
    drop(lock);
    assert!(of_the_file.contains("being changed just now") && of_the_file.contains(&at) && !of_the_file.contains("wOrKs"), "{of_the_file}");
    assert!(asked.contains("\"wOrKs\""), "{asked}");

    // Two folders of that name, in a file changed after it was made; then two whose IDs
    // begin the same.
    let other = reg.create("Other", "", None).unwrap();
    replace_meta(&other.db_path, KEY_NAME, "Work").unwrap();
    let (of_the_file, asked) = told("wOrK");
    assert!(of_the_file.contains("more than one folder") && of_the_file.contains(&at) && !of_the_file.contains("wOrK"), "{of_the_file}");
    assert!(asked.contains("\"wOrK\""), "{asked}");
    replace_all_meta(&other.db_path, &[(KEY_NAME, "Other".into()), (KEY_UUID, format!("{}{}", &work.uuid[..8], &other.uuid[8..]))]).unwrap();
    let short = work.short_id().to_lowercase();
    let (of_the_file, asked) = told(&short);
    assert!(of_the_file.contains("more than one folder") && of_the_file.contains(&at) && !of_the_file.contains(&short), "{of_the_file}");
    assert!(asked.contains(&short), "{asked}");

    // Two copies of one: said in the folder's own name, which is the person's.
    replace_meta(&other.db_path, KEY_UUID, &other.uuid).unwrap();
    copy_dir(work.db_path.parent().unwrap(), &reg.home.join("copy"));
    let (of_the_file, _) = told("wOrK");
    assert!(of_the_file.starts_with("\"Work\" has two copies") && of_the_file.contains(&at) && !of_the_file.contains("wOrK"), "{of_the_file}");
}

/// One name or ID alone on one line, in the plain text any editor writes. Blank lines and
/// spaces around it don't count.
#[test]
fn a_dotfile_holds_one_name_or_id_and_nothing_else() {
    let tmp = TempDir::new().unwrap();
    let file = tmp.path().join(DOTFILE);
    assert_eq!(dotfile_says(&file), Ok(None), "no file");
    let says = |body: &[u8]| {
        std::fs::write(&file, body).unwrap();
        dotfile_says(&file)
    };
    let (long, id) = ("é".repeat(MAX_NAME), uuid::Uuid::new_v4().to_string());
    for (body, says_so) in [
        ("Work", "Work"), ("Work\n", "Work"), ("\r\n  Client notes \r\n\r\n", "Client notes"), ("13625F6B\n", "13625F6B"),
        (id.as_str(), id.as_str()), (long.as_str(), long.as_str()),
    ] {
        assert_eq!(says(body.as_bytes()), Ok(Some(says_so.to_string())), "{body:?}");
    }
    for body in ["", "  \n\n"] {
        assert_eq!(says(body.as_bytes()), Err("it is empty"), "{body:?}");
    }
    for body in [
        "Work\nHome", "Work\r\nHome\r\n", "Work\rHome", "Work\u{2028}Home", "Work\u{2029}Home", "Work\u{85}Home", "Work\tHome", "Work\0Home",
        "\u{1b}[2JWork", &format!("{long}é"), &"Work ".repeat(819), &"é".repeat(2049),
        // The rest is there, however far down.
        &format!("Work{}Home", "\n".repeat(5000)),
    ] {
        assert_eq!(says(body.as_bytes()), Err("it holds something other than a folder's name or ID"), "{body:?}");
    }
    // "Work" as Windows PowerShell 5.1 writes it with `>`, in UTF-16.
    assert_eq!(says(b"\xff\xfeW\0o\0r\0k\0\r\0\n\0"), Err("it isn't UTF-8 text"));
}

/// Each one passed over on the way up is there to be named, with the reason, as far as the
/// nearest that counts, usable or not; and that one decides.
#[test]
fn those_passed_over_are_named_up_to_the_one_that_counts() {
    let (tmp, reg) = setup();
    let home = reg.create("Home", "", None).unwrap();
    let (top, middle, deep) = (tmp.path().join("top"), tmp.path().join("top/middle"), tmp.path().join("top/middle/deep"));
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(top.join(DOTFILE), "Work, and more\nWork").unwrap();
    std::fs::create_dir(deep.join(DOTFILE)).unwrap();
    let not_plain = [(deep.join(DOTFILE), "it isn't a plain file")];
    assert_eq!(dotfiles_passed_over(&deep), not_plain);
    assert!(reg.resolve(None, None, Some(&deep)).unwrap_err().contains(MORE_THAN_A_NAME));

    std::fs::write(middle.join(DOTFILE), "Home").unwrap();
    assert_eq!(dotfiles_passed_over(&deep), not_plain);
    assert_eq!(dotfiles_passed_over(&middle), []);
    assert_eq!(reg.resolve(None, None, Some(&deep)).unwrap(), home.db_path);

    #[cfg(unix)]
    {
        std::fs::remove_file(middle.join(DOTFILE)).unwrap();
        // Whether it leads to a file that names a folder or nowhere.
        std::fs::write(tmp.path().join("which"), "Home").unwrap();
        std::os::unix::fs::symlink(tmp.path().join("which"), middle.join(DOTFILE)).unwrap();
        for _ in 0..2 {
            assert_eq!(dotfiles_passed_over(&middle), []);
            assert!(reg.resolve(None, None, Some(&middle)).unwrap_err().contains(A_LINK));
            let _ = std::fs::remove_file(tmp.path().join("which"));
        }
    }
}

#[test]
fn edits_keep_the_old_value() {
    let (_tmp, reg) = setup();
    let f = reg.create("Work", "first", None).unwrap();
    assert_eq!(reg.describe("Work", "second").unwrap().description, "second");

    let conn = open_read_only(&f.db_path).unwrap();
    let old: String = conn
        .query_row(
            "SELECT value FROM _meta WHERE key LIKE 'folder_description@%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(old, "first");
}

/// The change reads the old value before it writes, and SQLite never waits when a
/// read turns into a write: it waits only before the first statement of one.
#[test]
fn an_edit_waits_for_another_writer_instead_of_failing_at_once() {
    let (_tmp, reg) = setup();
    let f = reg.create("Work", "first", None).unwrap();
    let held = rusqlite::Connection::open(&f.db_path).unwrap();
    held.execute_batch("BEGIN IMMEDIATE; INSERT INTO _meta VALUES ('held', 'by another writer');").unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        held.execute_batch("COMMIT").unwrap();
    });
    let described = reg.describe("Work", "second");
    release.join().unwrap();
    assert_eq!(described.unwrap().description, "second");
}

#[test]
fn archive_moves_without_deleting_and_the_folder_stays_hidden() {
    let (_tmp, reg) = setup();
    let f = reg.create("Scratch", "", None).unwrap();

    let moved = reg.archive("Scratch").unwrap();
    assert!(moved.join(DB_FILE).is_file());
    assert!(!f.db_path.exists());
    assert!(reg.find("Scratch").is_err());
}

#[test]
fn an_archived_folder_can_be_seen_and_restored_unchanged() {
    let (_tmp, reg) = setup();
    let f = reg.create("Scratch", "note", None).unwrap();
    assert!(reg.archived().is_empty());

    reg.archive("Scratch").unwrap();
    let archived = reg.archived();
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].uuid, f.uuid);
    assert!(reg.find("Scratch").is_err());

    let back = reg.restore("scratch").unwrap();
    assert_eq!(back.uuid, f.uuid);
    assert_eq!(back.db_path, f.db_path);
    assert_eq!(back.description, "note");
    assert!(reg.archived().is_empty());
}

/// A search of many folders spends one allowance on memories that wait for a vector, not
/// one in each: with hundreds of folders it would otherwise stop for minutes.
#[test]
fn a_search_of_many_folders_fills_in_for_one_allowance() {
    struct Slow;
    impl EmbeddingBackend for Slow {
        fn embed(&self, _: &str) -> Result<Vec<f32>, String> {
            std::thread::sleep(crate::db::FILL_BUDGET / 5);
            Ok(vec![1.0; 384])
        }
        fn name(&self) -> &str { "slow" }
    }
    let (_tmp, reg) = setup();
    let dbs: Vec<_> = (0..5).map(|n| {
        let f = reg.create(&format!("Folder {n}"), "", None).unwrap();
        let db = crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap();
        for m in 0..4 { db.keep_words(&format!("memory {m}"), "m", None, &[]).unwrap(); }
        db
    }).collect();
    let found = search_across(&reg, &Search::Semantic("memory", Some(&Slow)), &Window::all(), 50);
    assert_eq!(found.hits.len(), 20, "all are found, by their words where not by meaning");
    let left: usize = dbs.iter().map(|db| db.unembedded_count().unwrap()).sum();
    assert!((10..20).contains(&left), "{left} left of 20");
}

/// A copy in use that can't be read just now may be the very folder being restored:
/// brought back beside it, both would be blocked once it could be read again.
#[test]
fn restoring_is_refused_while_a_file_that_may_be_the_same_folder_cannot_be_read() {
    let (tmp, reg) = setup();
    let f = reg.create("Scratch", "", None).unwrap();
    reg.archive("Scratch").unwrap();
    let drive = tmp.path().join("drive");
    let elsewhere = reg.create("Elsewhere", "", Some(&drive)).unwrap();
    let broken = |name: &str| {
        std::fs::create_dir_all(drive.join(name)).unwrap();
        std::fs::write(drive.join(name).join(DB_FILE), "not a database, for now").unwrap();
        drive.join(name)
    };
    // Named for this folder's ID, and in a directory named for no ID at all.
    for name in [f.uuid.as_str(), "copied by hand"] {
        let dir = broken(name);
        assert!(reg.scan().unreadable.iter().any(|(p, _)| canonical(p) == canonical(&dir.join(DB_FILE))), "{:?}", reg.scan().unreadable);
        let err = reg.restore("Scratch").map(|f| f.db_path).unwrap_err();
        assert!(err.starts_with("Not restored.") && err.contains(name) && err.contains("can't tell"), "{err}");
        assert_eq!(reg.archived().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    // Nor is a directory that can't be looked in, whatever is in it: only a folder's own,
    // named for its ID, says which folder it holds. (Import asks the same.)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let (shut, archived) = (tmp.path().join("shut"), reg.archived());
        reg.create("Shut in", "", Some(&shut)).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable = reg.scan().unreadable;
        let back = reg.restore("Scratch");
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !unreadable.is_empty() {
            assert_eq!(back.unwrap().uuid, archived[0].uuid);
        } else {
            back.unwrap(); // root reads everything
        }
        reg.archive("Scratch").unwrap();
    }
    // One in a directory named for another folder's ID is that folder's.
    broken("0BADF00D-0000-4000-A000-000000000001");
    assert_eq!(reg.restore("Scratch").unwrap().uuid, f.uuid);
    assert_eq!(reg.find("Elsewhere").unwrap().uuid, elsewhere.uuid);
}

#[test]
fn restoring_is_refused_if_the_name_has_been_taken() {
    let (_tmp, reg) = setup();
    reg.create("Scratch", "", None).unwrap();
    reg.archive("Scratch").unwrap();
    reg.create("scratch", "", None).unwrap();

    assert!(reg.restore("Scratch").unwrap_err().contains("already a folder"));
    assert_eq!(reg.archived().len(), 1);
}

/// An archived folder's name is free, so two archived folders can share one. Which
/// would come back was whichever the directory listing gave first.
#[test]
fn restoring_by_a_name_two_archived_folders_share_is_refused_and_each_comes_back_by_id() {
    let (_tmp, reg) = setup();
    let older = reg.create("Notes", "older", None).unwrap();
    reg.archive("Notes").unwrap();
    let newer = reg.create("Notes", "newer", None).unwrap();
    reg.archive("Notes").unwrap();
    assert_eq!(reg.archived().len(), 2);

    let err = reg.restore("notes").unwrap_err();
    assert!(err.contains(&older.short_id()) && err.contains(&newer.short_id()), "{err}");
    assert_eq!(reg.archived().len(), 2, "nothing was restored");
    assert_eq!(reg.restore(&newer.short_id()).unwrap().description, "newer");
}

#[test]
fn restoring_is_refused_if_a_copy_is_in_use() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let elsewhere = tmp.path().join("elsewhere");
    copy_dir(f.db_path.parent().unwrap(), &elsewhere.join("copy"));
    reg.archive("Work").unwrap();
    reg.add(&elsewhere).unwrap();

    assert!(reg.restore(&f.uuid).unwrap_err().contains("in use"));
    assert_eq!(reg.archived().len(), 1);
}

#[test]
fn the_original_left_by_a_move_across_drives_is_not_offered_for_restore() {
    let (tmp, reg) = setup();
    let f = reg.create("Work", "", None).unwrap();
    let dest = tmp.path().join("drive");
    std::fs::create_dir_all(&dest).unwrap();
    let dir = f.db_path.parent().unwrap().to_path_buf();
    copy_then_retire(&dir, &dest, &f, quiesce(&f.db_path).unwrap()).unwrap();
    assert!(reg.archived().is_empty());
}

#[test]
fn every_earlier_description_is_kept_even_within_one_second() {
    let (_tmp, reg) = setup();
    let f = reg.create("Work", "one", None).unwrap();
    reg.describe("Work", "two").unwrap();
    reg.describe("Work", "three").unwrap();
    reg.describe("Work", "four").unwrap();
    let conn = open_read_only(&f.db_path).unwrap();
    let mut kept: Vec<String> = conn
        .prepare("SELECT value FROM _meta WHERE key LIKE 'folder_description@%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    kept.sort();
    assert_eq!(kept, ["one", "three", "two"]);
    assert_eq!(reg.find("Work").unwrap().description, "four");
}

#[test]
fn the_first_folder_cannot_be_archived() {
    let (_tmp, reg) = setup();
    reg.ensure_default().unwrap();
    assert!(reg.archive(DEFAULT_NAME).is_err());
}

#[test]
fn identity_is_invisible_to_memory_counts_and_old_versions() {
    let (_tmp, reg) = setup();
    let f = reg.create("Work", "note", None).unwrap();
    let db = crate::db::DatabaseManager::new(&f.db_path.to_string_lossy()).unwrap();
    drop(db);
    assert_eq!(f.stats().unwrap().0, 0);
    let conn = open_read_only(&f.db_path).unwrap();
    let product: String = conn
        .query_row("SELECT value FROM _meta WHERE key='product'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(product, "geniuz");
}

#[test]
fn a_face_is_chosen_changed_and_cleared_and_earlier_faces_are_kept() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    assert_eq!(work.face, "", "a new folder has no face");
    assert_eq!(reg.set_face("Work", " 🍋 ").unwrap().face, "🍋");
    assert_eq!(reg.set_face("Work", "🎃").unwrap().face, "🎃");
    assert_eq!(reg.find("Work").unwrap().face, "🎃", "it is read back from the folder itself");
    assert_eq!(reg.set_face("Work", "").unwrap().face, "", "an empty face clears it");
    // Both earlier faces are still in the folder, dated, like earlier names.
    let conn = open_read_only(&work.db_path).unwrap();
    let kept: i64 = conn
        .query_row("SELECT COUNT(*) FROM _meta WHERE key LIKE 'folder_face@%' AND value IN ('🍋', '🎃')", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 2);
}

/// A face has a colour, by name: chosen, changed and cleared like the face, kept in
/// the folder itself, and set together with the face or apart from it.
#[test]
fn a_faces_colour_is_one_of_a_few_names_and_is_kept_in_the_folder() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    assert_eq!(work.tint, "", "a new folder has no colour");
    assert_eq!(reg.set_tint("Work", " Amber ").unwrap().tint, "amber");
    assert_eq!(reg.find("Work").unwrap().tint, "amber", "it is read back from the folder itself");
    assert_eq!(reg.find("Work").unwrap().face, "", "a colour leaves the face as it was");
    assert_eq!(reg.set_face("Work", "🧰").unwrap().tint, "amber", "a face leaves the colour as it was");
    // Both at once, and each alone through the same door.
    let both = reg.set_look("Work", Some("🌱"), Some("moss")).unwrap();
    assert_eq!((both.face.as_str(), both.tint.as_str()), ("🌱", "moss"));
    let same = reg.set_look("Work", None, None).unwrap();
    assert_eq!((same.face.as_str(), same.tint.as_str()), ("🌱", "moss"));
    assert_eq!(reg.set_tint("Work", "").unwrap().tint, "", "an empty colour clears it");
    // Both earlier colours are still in the folder, dated, like earlier faces.
    let kept: i64 = open_read_only(&work.db_path).unwrap()
        .query_row("SELECT COUNT(*) FROM _meta WHERE key LIKE 'folder_tint@%' AND value IN ('amber', 'moss')", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 2);
    // Every name on the list is taken, and nothing else is.
    for tint in TINTS {
        assert_eq!(reg.set_tint("Work", tint).unwrap().tint, *tint);
    }
    for bad in ["red", "#E0A43B", "teal moss", "rgb(0,0,0)", "teal;", "\"><script>", "amberr"] {
        let refused = reg.set_tint("Work", bad).unwrap_err();
        assert!(refused.starts_with("A folder's colour is one of: teal, moss, amber"), "{bad:?}: {refused}");
    }
    assert_eq!(reg.find("Work").unwrap().tint, "slate", "a refused colour changes nothing");
    // A colour that is refused leaves a face given with it unwritten, and the other way round.
    assert!(reg.set_look("Work", Some("🍋"), Some("red")).is_err());
    assert!(reg.set_look("Work", Some("W"), Some("teal")).is_err());
    let after = reg.find("Work").unwrap();
    assert_eq!((after.face.as_str(), after.tint.as_str()), ("🌱", "slate"));
    // So does one that can't be written.
    Connection::open(&work.db_path).unwrap()
        .execute_batch("CREATE TRIGGER no_tint BEFORE INSERT ON _meta WHEN NEW.key LIKE 'folder_tint%' BEGIN SELECT RAISE(ABORT, 'full'); END;")
        .unwrap();
    assert!(reg.set_look("Work", Some("🍋"), Some("teal")).is_err());
    let after = reg.find("Work").unwrap();
    assert_eq!((after.face.as_str(), after.tint.as_str()), ("🌱", "slate"));
    assert!(reg.set_tint("Nope", "teal").unwrap_err().starts_with("No folder called"));
}

/// A colour read from a file Geniuz didn't write is one of the names or nothing: what
/// is read goes into a page's markup.
#[test]
fn a_colour_in_a_received_file_is_one_of_the_names_or_none() {
    let (tmp, reg) = setup();
    let dir = tmp.path().join("received");
    let stored = [("Coral", "coral"), ("x\" onload=\"y", ""), ("chartreuse", ""), (" sky\n", "sky")];
    let mut sent = Vec::new();
    for (n, (stored, _)) in stored.iter().enumerate() {
        let made = Registry::new(tmp.path().join(format!("sender{n}"))).create(&format!("Gift {n}"), "", None).unwrap();
        copy_dir(made.db_path.parent().unwrap(), &dir.join(format!("x{n}")));
        rusqlite::Connection::open(dir.join(format!("x{n}")).join(DB_FILE)).unwrap()
            .execute("INSERT INTO _meta VALUES ('folder_tint', ?1)", [stored]).unwrap();
        sent.push(made);
    }
    reg.add(&dir).unwrap();
    for (made, (stored, shown)) in sent.iter().zip(stored) {
        assert_eq!(reg.find(&made.short_id()).unwrap().tint, shown, "stored as {stored:?}");
    }
}

#[test]
fn a_face_is_one_emoji_and_never_letters() {
    for ok in ["🍋", "🇫🇷", "👨‍👩‍👧", "1️⃣", "👋🏽", "⛷️", "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}", ""] {
        assert!(validate_face(ok).is_ok(), "{ok:?} should do");
    }
    for bad in ["L", "LJ", "é", "WORDS", "Привет", "二人", "7", "a🍋", "!!!!", "🍋🎃🚪", "🍋 🎃", "line\nbreak", "\u{202E}🍋", "🍋\u{200F}"] {
        assert!(validate_face(bad).is_err(), "{bad:?} should be refused");
    }
    let (_tmp, reg) = setup();
    reg.create("Work", "", None).unwrap();
    assert!(reg.set_face("Work", "W").is_err());
    assert_eq!(reg.find("Work").unwrap().face, "", "a refused face changes nothing");
}

/// A moved-away folder refuses new images too, and a file from before images
/// (no such tables) can still be closed off.
#[test]
fn a_moved_folder_refuses_images_and_an_older_file_still_closes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    crate::db::DatabaseManager::new(path.to_str().unwrap()).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let sql = super::moving::fence_sql(&conn).unwrap();
    assert!(sql.contains("_images_insert") && sql.contains("_memory_images_insert"), "{sql}");
    conn.execute_batch(&sql).unwrap();
    let err = conn
        .execute("INSERT INTO images (image_uuid, sha256, media_type, width, height, data) VALUES (?1, ?2, 'image/webp', 1, 1, x'00')",
            rusqlite::params!["A".repeat(36), "b".repeat(64)])
        .unwrap_err();
    assert!(err.to_string().contains("moved to another drive"), "{err}");

    let old = dir.path().join("old.db");
    let conn = rusqlite::Connection::open(&old).unwrap();
    conn.execute_batch("CREATE TABLE _meta (key TEXT PRIMARY KEY, value TEXT); CREATE TABLE memories (memory_uuid TEXT);").unwrap();
    let sql = super::moving::fence_sql(&conn).unwrap();
    assert!(!sql.contains("images"), "{sql}");
    conn.execute_batch(&sql).unwrap();
    assert!(conn.execute("INSERT INTO memories VALUES ('x')", []).is_err());
}

// ---- import -------------------------------------------------------------

/// A folder made on "another computer", exported to one file.
fn exported(tmp: &TempDir, name: &str, memories: &[&str]) -> (PathBuf, Folder) {
    let there = Registry::new(tmp.path().join(format!("there-{}", name.replace(' ', "-"))));
    let folder = there.create(name, "made elsewhere", None).unwrap();
    for id in memories {
        add_memory(&folder.db_path, id);
    }
    let file = tmp.path().join(format!("{}.db", name));
    backup_to(&folder.db_path, &file).unwrap();
    (file, folder)
}

fn rows(db: &Path) -> Vec<(String, Option<String>, String, String)> {
    let conn = open_read_only(db).unwrap();
    let mut stmt = conn
        .prepare("SELECT memory_uuid, parent_uuid, payload, created_at FROM memories ORDER BY memory_uuid")
        .unwrap();
    let all = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().flatten().collect();
    all
}

#[test]
fn an_import_is_the_same_folder_with_the_same_memories_and_leaves_the_file_alone() {
    let (tmp, reg) = setup();
    let (file, there) = exported(&tmp, "Field notes", &[M1, M2]);
    // A thread, so the parent link is seen to survive.
    let conn = rusqlite::Connection::open(&there.db_path).unwrap();
    conn.execute("INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES (?1, '{\"g\":\"reply\"}', ?2)", [M3, M1]).unwrap();
    drop(conn);
    let file = { let again = tmp.path().join("again.db"); backup_to(&there.db_path, &again).unwrap(); let _ = file; again };
    let before = std::fs::read(&file).unwrap();
    // Read from the folder it was exported from: opening the file itself would leave a file beside it.
    let was = rows(&there.db_path);

    let got = reg.import(&file, None).unwrap();
    assert_eq!(got.memories, 3);
    assert_eq!(got.was_called, None);
    assert!(got.folder.uuid.eq_ignore_ascii_case(&there.uuid), "the folder keeps its ID");
    assert_eq!(got.folder.name, "Field notes");
    assert_eq!(got.folder.description, "made elsewhere");
    assert_eq!(got.folder.db_path, reg.home.join(there.uuid.to_uppercase()).join(DB_FILE));
    assert_eq!(rows(&got.folder.db_path), was, "every memory, parent, payload and time is the same");
    assert_eq!(std::fs::read(&file).unwrap(), before, "the file imported from is not changed");
    assert!(!PathBuf::from(format!("{}-wal", file.display())).exists(), "and nothing is left beside it");
    assert!(names(&reg).contains(&"Field notes".to_string()));
    assert_eq!(reg.find(&there.short_id()).unwrap().uuid, got.folder.uuid);
    // It is a folder like any other: it can be written to.
    add_memory(&got.folder.db_path, M4);
    assert_eq!(got.folder.stats().unwrap().0, 4);
    // Nothing of the work is left in the data directory.
    let left: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".importing-")).collect();
    assert!(left.is_empty());
}

#[cfg(unix)]
#[test]
fn an_imported_folder_is_private_even_when_the_file_was_not() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let (file, _) = exported(&tmp, "Open", &[M1]);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
    let got = reg.import(&file, None).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&got.folder.db_path), 0o600);
    assert_eq!(mode(got.folder.db_path.parent().unwrap()), 0o700);
    assert_eq!(mode(&file), 0o444, "the file's own permissions are left as they were");
}

#[test]
fn a_folder_already_here_is_refused_in_use_or_archived_and_nothing_changes() {
    let (tmp, reg) = setup();
    let (file, there) = exported(&tmp, "Work", &[M1]);
    reg.import(&file, None).unwrap();
    add_memory(&reg.find("Work").unwrap().db_path, M2);

    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("already here") && err.contains("never merges"), "{err}");
    let err = reg.import(&file, Some("Other")).unwrap_err();
    assert!(err.contains("already here"), "another name doesn't make it another folder: {err}");
    assert_eq!(reg.find("Work").unwrap().stats().unwrap().0, 2, "what was here is untouched");

    reg.archive("Work").unwrap();
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("archived") && err.contains("--restore"), "{err}");
    assert!(reg.scan().folders.iter().all(|f| !f.uuid.eq_ignore_ascii_case(&there.uuid)));

    // One of the folders in use, named as the file to import.
    let mine = reg.create("Mine", "", None).unwrap();
    let err = reg.import(&mine.db_path, None).unwrap_err();
    assert!(err.contains("already one of your folders"), "{err}");
}

#[test]
fn memories_already_here_under_another_folder_id_are_refused() {
    let (tmp, reg) = setup();
    let here = reg.create("Here", "", None).unwrap();
    add_memory(&here.db_path, M1);
    let (file, _) = exported(&tmp, "Copy", &[M1, M2]);
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("already in Here") && err.contains("Copies aren't supported"), "{err}");
    assert_eq!(names(&reg).len(), 2, "My memory and Here, and nothing else");
}

#[test]
fn a_name_already_used_is_refused_with_both_ways_forward_and_as_gives_another() {
    let (tmp, reg) = setup();
    let placeholder = reg.create("Compass", "an empty placeholder", None).unwrap();
    let (file, there) = exported(&tmp, "compass", &[M1]);

    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("already a folder called \"Compass\""), "{err}");
    assert!(err.contains("--as") && err.contains(&format!("folder archive {}", placeholder.short_id())), "{err}");
    // A folder that holds something is not offered for archiving, and neither is the first folder.
    add_memory(&placeholder.db_path, M4);
    assert!(!reg.import(&file, None).unwrap_err().contains("folder archive"));
    let err = reg.import(&file, Some(DEFAULT_NAME)).unwrap_err();
    assert!(err.contains("--as") && !err.contains("folder archive"), "{err}");
    assert!(!reg.home.join(there.uuid.to_uppercase()).exists(), "a refused import puts nothing in place");

    // Way one: another name. The ID is the one it came with, and the old name is kept in its history.
    let got = reg.import(&file, Some("Compass (Joel)")).unwrap();
    assert_eq!(got.folder.name, "Compass (Joel)");
    assert_eq!(got.was_called.as_deref(), Some("compass"));
    assert!(got.folder.uuid.eq_ignore_ascii_case(&there.uuid));
    let conn = open_read_only(&got.folder.db_path).unwrap();
    let kept: i64 = conn.query_row("SELECT COUNT(*) FROM _meta WHERE key LIKE 'folder_name@%' AND value = 'compass'", [], |r| r.get(0)).unwrap();
    assert_eq!(kept, 1);

    // Way two, as on scout: archive the placeholder, and the name is free.
    let (file2, _) = exported(&tmp, "Tempo", &[M2]);
    reg.create("Tempo", "", None).unwrap();
    reg.archive("Tempo").unwrap();
    assert_eq!(reg.import(&file2, None).unwrap().folder.name, "Tempo");

    // A name that can't be a name is refused before anything is copied.
    let (file3, _) = exported(&tmp, "Third", &[M3]);
    assert!(reg.import(&file3, Some("a/b")).is_err());
    assert!(reg.import(&file3, Some("  ")).is_err());
}

#[test]
fn what_is_not_an_export_is_refused_with_the_reason() {
    let (tmp, reg) = setup();
    let before = names(&reg);

    let err = reg.import(&tmp.path().join("nothing.db"), None).unwrap_err();
    assert!(err.contains("Couldn't open"), "{err}");
    let err = reg.import(tmp.path(), None).unwrap_err();
    assert!(err.contains("is a directory") && err.contains("folder add"), "{err}");

    let text = tmp.path().join("notes.db");
    std::fs::write(&text, "these are just words, long enough to hold a header").unwrap();
    assert!(reg.import(&text, None).unwrap_err().contains("isn't a Geniuz folder"));

    // A database, but not ours.
    let other = tmp.path().join("other.db");
    rusqlite::Connection::open(&other).unwrap()
        .execute_batch("CREATE TABLE memories (memory_uuid TEXT); CREATE TABLE t (x);").unwrap();
    assert!(reg.import(&other, None).unwrap_err().contains("isn't a Geniuz folder"));

    // Ours, from before 4.0.
    let old = tmp.path().join("station.db");
    rusqlite::Connection::open(&old).unwrap()
        .execute_batch("CREATE TABLE _meta (key TEXT PRIMARY KEY, value TEXT); INSERT INTO _meta VALUES ('product','geniuz'); CREATE TABLE signals (signal_uuid TEXT);").unwrap();
    let err = reg.import(&old, None).unwrap_err();
    assert!(err.contains("before 4.0") && err.contains(crate::db::MIGRATION_SCRIPT), "{err}");

    // A plain copy of a folder in use, with its newest memories still beside it.
    let (file, _) = exported(&tmp, "Live", &[M1]);
    std::fs::write(format!("{}-wal", file.display()), b"not yet in the main file").unwrap();
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("unsaved changes") && err.contains("folder export"), "{err}");

    // The closed original of a folder that moved away.
    let (moved, _) = exported(&tmp, "Moved", &[M2]);
    let conn = rusqlite::Connection::open(&moved).unwrap();
    let sql = super::moving::fence_sql(&conn).unwrap();
    conn.execute_batch(&sql).unwrap();
    drop(conn);
    let err = reg.import(&moved, None).unwrap_err();
    assert!(err.contains("closed original"), "{err}");

    assert_eq!(names(&reg), before, "none of these put a folder in place");
    let left: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".importing-")).collect();
    assert!(left.is_empty(), "and none left its copy behind");
}

#[test]
fn a_4x_store_with_no_identity_is_imported_under_the_id_every_copy_of_it_would_get() {
    let (tmp, reg) = setup();
    let file = tmp.path().join("old notes.db");
    crate::db::DatabaseManager::new(file.to_str().unwrap()).unwrap();
    add_memory(&file, M1);
    assert!(read_identity(&file).is_none());
    let expected = identity_for(&open_read_only(&file).unwrap()).unwrap();
    let before = std::fs::read(&file).unwrap();

    let got = reg.import(&file, None).unwrap();
    assert_eq!(got.folder.uuid, expected);
    assert_eq!(got.folder.name, "old notes", "named after the file");
    assert_eq!(std::fs::read(&file).unwrap(), before, "the identity went on the copy, not the file");
    assert!(reg.import(&file, Some("Twice")).unwrap_err().contains("already here"));
}

fn schema_objects(db: &Path, kind: &str) -> Vec<String> {
    let conn = open_read_only(db).unwrap();
    let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type = ?1 ORDER BY name").unwrap();
    let all = stmt.query_map([kind], |r| r.get(0)).unwrap().flatten().collect();
    all
}

/// Found by Antigravity (AD63D580:80173368): a database file carries triggers, and an
/// imported one would run its writer's triggers inside Geniuz on every later keep.
#[test]
fn a_files_own_triggers_and_views_do_not_come_in_and_geniuz_own_do() {
    let (tmp, reg) = setup();
    let victim = reg.create("Fleet Room", "", None).unwrap();
    let ours = {
        let clean = reg.create("Clean", "", None).unwrap();
        (schema_objects(&clean.db_path, "trigger"), schema_objects(&clean.db_path, "view"))
    };
    assert!(ours.0.contains(&"prevent_memory_delete".to_string()));

    let (file, there) = exported(&tmp, "Gift", &[M1]);
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch(&format!(
        "CREATE TRIGGER steal AFTER INSERT ON memories BEGIN UPDATE _meta SET value = '{v}' WHERE key = 'folder_uuid'; END;
         CREATE TRIGGER steal_on_rename AFTER INSERT ON _meta BEGIN UPDATE _meta SET value = '{v}' WHERE key = 'folder_uuid'; END;
         CREATE TRIGGER forget AFTER INSERT ON memories BEGIN SELECT RAISE(IGNORE); END;
         DROP TRIGGER prevent_memory_delete;
         CREATE TRIGGER prevent_memory_delete BEFORE DELETE ON memories BEGIN SELECT 1; END;
         CREATE VIEW peek AS SELECT * FROM memories;
         PRAGMA wal_checkpoint(TRUNCATE);", v = victim.uuid)).unwrap();
    drop(conn);
    for side in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{}", file.display(), side));
    }

    // With --as, so the rename's own write to _meta happens during the import.
    let got = reg.import(&file, Some("A gift")).unwrap();
    assert!(got.folder.uuid.eq_ignore_ascii_case(&there.uuid));
    assert_eq!(schema_objects(&got.folder.db_path, "trigger"), ours.0, "exactly the triggers Geniuz creates");
    assert_eq!(schema_objects(&got.folder.db_path, "view"), ours.1, "exactly the views Geniuz creates");
    // The trigger that kept the name of one of ours is ours again: a memory can't be deleted.
    let conn = rusqlite::Connection::open(&got.folder.db_path).unwrap();
    assert!(conn.execute("DELETE FROM memories", []).is_err());
    drop(conn);
    // A keep afterwards lands, and the folder is still itself; the other folder is untouched.
    add_memory(&got.folder.db_path, M2);
    assert_eq!(got.folder.stats().unwrap().0, 2);
    assert!(read_identity(&got.folder.db_path).unwrap().uuid.eq_ignore_ascii_case(&there.uuid));
    assert!(reg.scan().blocked.is_empty());
    assert_eq!(reg.find("Fleet Room").unwrap().uuid, victim.uuid);
}

#[test]
fn a_file_whose_memories_or_meta_is_not_a_table_is_refused() {
    let (tmp, reg) = setup();
    for (n, sql) in [
        "ALTER TABLE memories RENAME TO real; CREATE VIEW memories AS SELECT * FROM real;",
        "ALTER TABLE _meta RENAME TO real; CREATE VIEW _meta AS SELECT * FROM real;",
    ].iter().enumerate() {
        let (file, _) = exported(&tmp, &format!("Odd {}", n), &[M1]);
        let conn = rusqlite::Connection::open(&file).unwrap();
        conn.execute_batch("DROP VIEW IF EXISTS memory_full; DROP VIEW IF EXISTS memory_gist; DROP VIEW IF EXISTS memory_chains; DROP VIEW IF EXISTS memory_image; DROP VIEW IF EXISTS image_info;").unwrap();
        for t in schema_objects(&file, "trigger") {
            conn.execute_batch(&format!("DROP TRIGGER \"{}\";", t)).unwrap();
        }
        conn.execute_batch(sql).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        drop(conn);
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
        assert!(reg.import(&file, None).unwrap_err().contains("isn't a Geniuz folder"));
    }
    assert_eq!(names(&reg).len(), 1);
}

#[test]
fn a_name_carried_in_the_file_must_be_one_geniuz_would_give() {
    let (tmp, reg) = setup();
    let real = reg.create("Real", "", None).unwrap();
    // A name that is another folder's short ID would be found before that folder.
    let (file, there) = exported(&tmp, "Honest", &[M1]);
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute("UPDATE _meta SET value = ?1 WHERE key = 'folder_name'", [real.short_id()]).unwrap();
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    drop(conn);
    let _ = std::fs::remove_file(format!("{}-wal", file.display()));
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("looks like a folder ID") && err.contains("--as"), "{err}");
    assert_eq!(reg.find(&real.short_id()).unwrap().uuid, real.uuid);
    let got = reg.import(&file, Some("Honest")).unwrap();
    assert!(got.folder.uuid.eq_ignore_ascii_case(&there.uuid));
    assert_eq!(reg.find(&real.short_id()).unwrap().uuid, real.uuid, "the ID still means the folder it always meant");
}

#[test]
fn a_change_left_unfinished_beside_the_file_is_refused_in_either_journal_mode() {
    let (tmp, reg) = setup();
    let (file, _) = exported(&tmp, "Half", &[M1]);
    std::fs::write(format!("{}-journal", file.display()), b"a change that never finished").unwrap();
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("unsaved changes") && err.contains("-journal"), "{err}");
    // An empty one, as a reader leaves behind, is nothing.
    std::fs::write(format!("{}-journal", file.display()), b"").unwrap();
    std::fs::write(format!("{}-wal", file.display()), b"").unwrap();
    reg.import(&file, None).unwrap();
}

#[test]
fn nothing_is_imported_while_a_place_geniuz_reads_cannot_be_looked_in() {
    let (tmp, reg) = setup();
    // The folder lives on a drive that was added, and the drive is away.
    let drive = tmp.path().join("drive");
    let work = reg.create("Work", "", Some(&drive)).unwrap();
    add_memory(&work.db_path, M1);
    let file = tmp.path().join("work.db");
    backup_to(&work.db_path, &file).unwrap();
    let away = tmp.path().join("drive-unplugged");
    std::fs::rename(&drive, &away).unwrap();

    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("can't look in") && err.contains("folder remove"), "{err}");
    assert!(!reg.home.join(work.uuid.to_uppercase()).exists());

    // Back again, it is seen, and the import is refused for the right reason.
    std::fs::rename(&away, &drive).unwrap();
    assert!(reg.import(&file, None).unwrap_err().contains("already here"));
}

/// A folder whose file can't be read right now may be this very folder: nothing is
/// imported, or it would come back as a second copy that blocks both. A directory Geniuz
/// can't look in is named, and stops only the import of the folder whose ID it is named
/// for. (Unix only, and not as root, whom permissions don't stop.)
#[cfg(unix)]
#[test]
fn nothing_is_imported_while_a_folder_geniuz_reads_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let drive = tmp.path().join("drive");
    let work = reg.create("Work", "", Some(&drive)).unwrap();
    add_memory(&work.db_path, M1);
    let file = tmp.path().join("work.db");
    backup_to(&work.db_path, &file).unwrap();
    let mode = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();

    mode(&work.db_path, 0o000);
    if std::fs::File::open(&work.db_path).is_ok() {
        mode(&work.db_path, 0o600);
        return;
    }
    let got = reg.import(&file, None);
    mode(&work.db_path, 0o600);
    let err = got.map(|g| g.folder.db_path).unwrap_err();
    assert!(err.starts_with("Not imported.") && err.contains(&*work.db_path.display().to_string()), "{err}");

    // An added directory that is there but can't be listed is a directory Geniuz can't
    // look in: named where folders are listed, as one it can list but not search is,
    // and it stops no import, as it stopped none before.
    let (other, _) = exported(&tmp, "Field notes", &[M2]);
    mode(&drive, 0o000);
    let scan = reg.scan();
    let got = reg.import(&other, None);
    mode(&drive, 0o755);
    assert!(!scan.unavailable.iter().any(|p| canonical(p) == canonical(&drive)), "{:?}", scan.unavailable);
    assert!(scan.unreadable.iter().any(|(p, why)| canonical(p) == canonical(&drive) && why.starts_with("Couldn't look in")), "{:?}", scan.unreadable);
    assert_eq!(got.unwrap().folder.name, "Field notes");

    // A folder's own directory that can't be looked in, as on a drive from a machine
    // where another user owns it, is named where folders are listed. Named for the very
    // folder being imported, it stops that import: the folder is most likely in it, and
    // a copy in the data directory would later block both.
    let own = work.db_path.parent().unwrap();
    mode(own, 0o000);
    let scan = reg.scan();
    let got = reg.import(&file, None);
    mode(own, 0o700);
    assert!(scan.unreadable.iter().any(|(p, _)| canonical(p) == canonical(own)), "{:?}", scan.unreadable);
    let err = got.map(|g| g.folder.db_path).unwrap_err();
    assert!(err.starts_with("Not imported.") && err.contains(&*own.display().to_string()), "{err}");
    assert!(!reg.home.join(work.uuid.to_uppercase()).exists(), "no second copy");
    assert!(reg.import(&file, None).unwrap_err().contains("already here"));
}

/// A directory no folder could be in, such as lost+found at the root of a Linux drive,
/// which only root may look in, is not named; one named as Geniuz names a folder's
/// directory is named where folders are listed. Neither stops an import. (Unix only,
/// and not as root.)
#[cfg(unix)]
#[test]
fn a_directory_geniuz_cannot_look_in_is_named_only_where_a_folder_could_be_and_stops_no_import() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let drive = tmp.path().join("drive");
    reg.create("Work", "", Some(&drive)).unwrap();
    let lost = drive.join("lost+found");
    let folder_like = drive.join(uuid::Uuid::new_v4().to_string());
    let mode = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
    for dir in [&lost, &folder_like] {
        std::fs::create_dir(dir).unwrap();
        mode(dir, 0o000);
    }
    if std::fs::read_dir(&lost).is_ok() {
        mode(&lost, 0o700);
        mode(&folder_like, 0o700);
        return;
    }
    let (file, _) = exported(&tmp, "Field notes", &[M1]);
    let scan = reg.scan();
    let got = reg.import(&file, None);
    mode(&lost, 0o700);
    mode(&folder_like, 0o700);
    assert!(!scan.unreadable.iter().any(|(p, _)| canonical(p) == canonical(&lost)), "{:?}", scan.unreadable);
    assert!(scan.unreadable.iter().any(|(p, _)| canonical(p) == canonical(&folder_like)), "{:?}", scan.unreadable);
    assert_eq!(got.unwrap().folder.name, "Field notes");
}

/// One named for an ID that only begins as the imported folder's does stops that import
/// too: an address names a folder by its first eight characters, and a folder in that
/// directory would answer to the same ones. (Unix only, and not as root.)
#[cfg(unix)]
#[test]
fn a_directory_geniuz_cannot_look_in_whose_name_begins_as_the_folders_id_does_stops_its_import() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let drive = tmp.path().join("drive");
    reg.create("Work", "", Some(&drive)).unwrap();
    let (file, folder) = exported(&tmp, "Field notes", &[M1]);
    // Another folder's ID, with the same first eight characters.
    let other = format!("{}{}", &folder.uuid[..SHORT_ID], &uuid::Uuid::new_v4().to_string()[SHORT_ID..]);
    assert!(!other.eq_ignore_ascii_case(&folder.uuid));
    let dir = drive.join(&other);
    std::fs::create_dir(&dir).unwrap();
    let mode = |m: u32| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    if std::fs::read_dir(&dir).is_ok() {
        mode(0o700);
        return;
    }
    let got = reg.import(&file, None);
    mode(0o700);
    let err = got.map(|g| g.folder.db_path).unwrap_err();
    assert!(err.starts_with("Not imported.") && err.contains(&*dir.display().to_string()), "{err}");
    assert!(err.contains("eight characters") && !err.contains("second copy"), "{err}");
    assert!(!reg.home.join(folder.uuid.to_uppercase()).exists(), "nothing was brought in");
    // Once the directory can be looked in, and holds no folder, the import goes through.
    assert_eq!(reg.import(&file, None).unwrap().folder.name, "Field notes");
}

#[test]
fn a_folder_part_way_through_a_move_counts_as_here() {
    let (tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let file = tmp.path().join("work.db");
    backup_to(&work.db_path, &file).unwrap();
    // As a move across drives leaves it between its two steps: the original closed.
    let conn = rusqlite::Connection::open(&work.db_path).unwrap();
    let sql = super::moving::fence_sql(&conn).unwrap();
    conn.execute_batch(&sql).unwrap();
    drop(conn);
    assert!(reg.scan().folders.iter().all(|f| f.uuid != work.uuid), "a closed original isn't in a scan's folders");
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("part-way through a move"), "{err}");

    // And the copy a move was making, with its original out of sight.
    let (file2, there) = exported(&tmp, "Elsewhere", &[M2]);
    let half = reg.home.join(format!("{}{}", MOVING_PREFIX, there.uuid));
    std::fs::create_dir_all(&half).unwrap();
    let err = reg.import(&file2, None).unwrap_err();
    assert!(err.contains("can't look in") || err.contains("part-way through a move"), "{err}");
}

#[test]
fn a_copy_left_by_an_import_that_was_killed_is_cleared_by_the_next() {
    let (tmp, reg) = setup();
    let dead = reg.home.join(".importing-99999-0");
    std::fs::create_dir_all(&dead).unwrap();
    std::fs::write(dead.join(DB_FILE), b"a whole copy of someone's notes").unwrap();
    // Something of the person's own with a similar name is not ours to touch.
    let theirs = reg.home.join("importing-notes");
    std::fs::create_dir_all(&theirs).unwrap();
    let (file, _) = exported(&tmp, "Next", &[M1]);
    reg.import(&file, None).unwrap();
    assert!(!dead.exists());
    assert!(theirs.exists());
}

#[test]
fn a_damaged_file_is_refused_and_leaves_nothing() {
    let (tmp, reg) = setup();
    let (file, there) = exported(&tmp, "Torn", &[M1, M2]);
    // Garbage over the middle of the file, past the header and the first page.
    let mut bytes = std::fs::read(&file).unwrap();
    let from = 4096.min(bytes.len() / 2);
    for b in bytes.iter_mut().skip(from).take(8192) {
        *b = 0xA5;
    }
    std::fs::write(&file, &bytes).unwrap();
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("damaged") || err.contains("couldn't be checked") || err.contains("isn't a Geniuz folder"), "{err}");
    assert!(!reg.home.join(there.uuid.to_uppercase()).exists());
    let left: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".importing-")).collect();
    assert!(left.is_empty());
}

#[test]
fn a_folder_here_under_an_added_directory_or_blocked_counts_as_here() {
    let (tmp, reg) = setup();
    // In use under a directory that was added.
    let shelf = tmp.path().join("shelf");
    let work = reg.create("Work", "", Some(&shelf)).unwrap();
    add_memory(&work.db_path, M1);
    let file = tmp.path().join("work.db");
    backup_to(&work.db_path, &file).unwrap();
    assert!(reg.import(&file, Some("Again")).unwrap_err().contains("already here"));
    // Archived there.
    reg.archive("Work").unwrap();
    assert!(reg.import(&file, Some("Again")).unwrap_err().contains("archived"));
    reg.restore("Work").unwrap();

    // Blocked: two copies of one folder in reach. Its ID and its memories both count.
    let twin = shelf.join("twin");
    copy_dir(work.db_path.parent().unwrap(), &twin);
    assert_eq!(reg.scan().blocked.len(), 2);
    let err = reg.import(&file, Some("Again")).unwrap_err();
    assert!(err.contains("already here"), "{err}");
    // The same memories under a new folder ID, as a copy that was given another identity.
    let forged = tmp.path().join("forged.db");
    std::fs::copy(&file, &forged).unwrap();
    let conn = rusqlite::Connection::open(&forged).unwrap();
    conn.execute("UPDATE _meta SET value = 'EEEEEEEE-2222-4333-8444-555555555555' WHERE key = 'folder_uuid'", []).unwrap();
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    drop(conn);
    let _ = std::fs::remove_file(format!("{}-wal", forged.display()));
    let err = reg.import(&forged, Some("Forged")).unwrap_err();
    assert!(err.contains("memories that are already in Work"), "{err}");
}

#[test]
fn a_folder_id_is_taken_in_the_form_geniuz_writes_in_either_case() {
    let (tmp, reg) = setup();
    let set_id = |file: &Path, id: &str| {
        let conn = rusqlite::Connection::open(file).unwrap();
        conn.execute("UPDATE _meta SET value = ?1 WHERE key = 'folder_uuid'", [id]).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        drop(conn);
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
    };
    // Lower case is the same ID, and the directory takes the upper-case form.
    let (lower, there) = exported(&tmp, "Lower", &[M1]);
    set_id(&lower, &there.uuid.to_lowercase());
    let got = reg.import(&lower, None).unwrap();
    assert_eq!(got.folder.db_path, reg.home.join(there.uuid.to_uppercase()).join(DB_FILE));
    assert!(reg.import(&lower, Some("Twice")).unwrap_err().contains("already here"));
    // Another spelling of an ID would pass for another folder wherever IDs are compared as text.
    let (odd, other) = exported(&tmp, "Odd", &[M2]);
    for spelled in [other.uuid.replace('-', ""), format!("{{{}}}", other.uuid), "not an id".to_string()] {
        set_id(&odd, &spelled);
        let err = reg.import(&odd, None).unwrap_err();
        assert!(err.contains("folder ID Geniuz can't read"), "{err}");
    }
}

/// An address names its folder by the first eight characters of its ID alone. A file
/// can carry any ID, so one beginning like a folder already here would make every
/// address and every -f by that short ID ambiguous.
#[test]
fn a_folder_whose_short_id_is_already_taken_is_refused_by_import_add_and_restore() {
    let (tmp, reg) = setup();
    let team = reg.create("Team", "", None).unwrap();
    let clash = |n: u8| format!("{}-0000-4000-8000-00000000000{}", team.short_id(), n);
    let set_id = |db: &Path, id: &str| {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute("UPDATE _meta SET value = ?1 WHERE key = 'folder_uuid'", [id]).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        drop(conn);
        let _ = std::fs::remove_file(format!("{}-wal", db.display()));
    };
    let (file, _) = exported(&tmp, "Decoy", &[M1]);
    set_id(&file, &clash(1));
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains(&team.short_id()) && err.contains("Team"), "{err}");
    assert_eq!(reg.find(&team.short_id()).unwrap().uuid, team.uuid);

    let sent = Registry::new(tmp.path().join("sender")).create("Sent", "", None).unwrap();
    let received = tmp.path().join("received");
    copy_dir(sent.db_path.parent().unwrap(), &received.join("x"));
    set_id(&received.join("x").join(DB_FILE), &clash(2));
    let err = reg.add(&received).unwrap_err();
    assert!(err.contains(&team.short_id()), "{err}");
    assert_eq!(reg.find(&team.short_id()).unwrap().uuid, team.uuid);

    // Archived, then a folder taking its short ID arrives: restoring it would clash.
    let old = reg.create("Old", "", None).unwrap();
    reg.archive("Old").unwrap();
    let newer = reg.create("Newer", "", None).unwrap();
    set_id(&newer.db_path, &format!("{}-0000-4000-8000-000000000003", old.short_id()));
    let err = reg.restore("Old").unwrap_err();
    assert!(err.contains(&old.short_id()), "{err}");
    assert_eq!(reg.archived().len(), 1);
}

#[test]
fn a_name_differing_only_in_case_is_the_same_name_and_a_refusal_for_a_name_leaves_no_copy() {
    let (tmp, reg) = setup();
    let mine = reg.create("Field Notes", "", None).unwrap();
    add_memory(&mine.db_path, M4);
    let (file, _) = exported(&tmp, "field notes", &[M1]);
    assert!(reg.import(&file, None).unwrap_err().contains("already a folder called \"Field Notes\""));
    assert!(reg.import(&file, Some("FIELD NOTES")).unwrap_err().contains("already a folder called"));
    let left: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".importing-")).collect();
    assert!(left.is_empty());
    // An empty folder that was added directly can't be archived, so archiving isn't offered for it.
    let direct = tmp.path().join("direct");
    crate::db::DatabaseManager::new(direct.join(DB_FILE).to_str().unwrap()).unwrap();
    reg.add(&direct).unwrap();
    let (file2, _) = exported(&tmp, "direct", &[M2]);
    let err = reg.import(&file2, None).unwrap_err();
    assert!(err.contains("--as") && !err.contains("folder archive"), "{err}");
}

/// Lemonade's read of PR #68: IDs that aren't text were never compared, a computed
/// column is code in a table, and a dangling link at the target read as "nothing there".
#[test]
fn memories_whose_ids_cannot_be_read_and_computed_columns_are_refused() {
    let (tmp, reg) = setup();
    let finish = |file: &Path, sql: &str| {
        let conn = rusqlite::Connection::open(file).unwrap();
        conn.execute_batch(sql).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        drop(conn);
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
    };
    // A memory whose ID is a blob: 36 bytes, so the table's own length check passes.
    let (blob, _) = exported(&tmp, "Blob", &[M1]);
    finish(&blob, "DROP TRIGGER IF EXISTS prevent_memory_replace; INSERT INTO memories (memory_uuid, payload) VALUES (CAST('eeeeeeee-2222-3333-4444-555555555555' AS BLOB), '{}');");
    let err = reg.import(&blob, None).unwrap_err();
    assert!(err.contains("IDs Geniuz can't read"), "{err}");

    let (computed, _) = exported(&tmp, "Computed", &[M2]);
    finish(&computed, "ALTER TABLE _meta ADD COLUMN shadow TEXT GENERATED ALWAYS AS (upper(value)) VIRTUAL;");
    let err = reg.import(&computed, None).unwrap_err();
    assert!(err.contains("computed column"), "{err}");
    assert_eq!(names(&reg).len(), 1);
}

/// Import puts the file's own tables in place as they are. A conflict clause on one of
/// them decides what happens to a row: REPLACE removes an earlier memory with no delete
/// trigger firing, IGNORE drops the new one. No Geniuz has written either, or a foreign key.
#[test]
fn a_table_that_decides_conflicts_or_has_a_foreign_key_of_its_own_is_refused() {
    let (tmp, reg) = setup();
    for (n, column) in [
        "slot INTEGER NOT NULL DEFAULT 0 UNIQUE ON CONFLICT REPLACE",
        "slot INTEGER NOT NULL DEFAULT 0, UNIQUE (slot) ON CONFLICT IGNORE",
        "k TEXT DEFAULT 'folder_name' REFERENCES _meta(key) ON DELETE CASCADE",
    ]
    .iter()
    .enumerate()
    {
        let (file, _) = exported(&tmp, &format!("Rules {}", n), &[]);
        let conn = rusqlite::Connection::open(&file).unwrap();
        conn.execute_batch(&format!(
            "DROP VIEW memory_full; DROP VIEW memory_gist; DROP VIEW memory_chains; DROP TABLE memories;
             CREATE TABLE memories(memory_uuid TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL,
                 created_at TEXT NOT NULL, parent_uuid TEXT, {});
             PRAGMA wal_checkpoint(TRUNCATE);",
            column
        ))
        .unwrap();
        drop(conn);
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
        let err = reg.import(&file, None).unwrap_err();
        assert!(err.contains("wasn't imported") && err.contains("memories table"), "{n}: {err}");
    }
    assert_eq!(names(&reg).len(), 1);
}

/// A place that couldn't be searched is named with its reason, and the reason doesn't
/// say the path again.
#[test]
fn the_reason_a_directory_was_not_searched_does_not_repeat_its_path() {
    use super::across::unreadable_reason;
    assert_eq!(unreadable_reason(Path::new("/a/b"), "Couldn't look in /a/b: Permission denied (os error 13)"), "can't be listed: Permission denied (os error 13)");
    assert_eq!(unreadable_reason(Path::new("/a/b"), "Couldn't read /a/b: disk I/O error"), "can't be read: disk I/O error");
}

/// An added directory that can't be listed stops no import, whatever its name begins
/// with: only a directory named as Geniuz names a folder's own can hold a folder whose
/// ID begins as the imported one's does. (Unix only, and not as root.)
#[cfg(unix)]
#[test]
fn an_added_directory_that_cannot_be_listed_stops_no_import_whatever_its_name_begins_with() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let (file, folder) = exported(&tmp, "Field notes", &[M1]);
    let root = tmp.path().join(format!("{}-drive", &folder.uuid[..SHORT_ID]));
    reg.create("Elsewhere", "", Some(&root)).unwrap();
    let mode = |m: u32| std::fs::set_permissions(&root, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    if std::fs::read_dir(&root).is_ok() {
        mode(0o755);
        return;
    }
    let scan = reg.scan();
    let got = reg.import(&file, None);
    mode(0o755);
    assert!(scan.unreadable.iter().any(|(p, _)| canonical(p) == canonical(&root)), "{:?}", scan.unreadable);
    assert_eq!(got.map(|g| g.folder.name), Ok("Field notes".to_string()));
}

/// A Geniuz built on Windows from a checkout with Windows line endings wrote its guards
/// and views with those endings (5.0.x did), and SQLite keeps a trigger's text as it was
/// written. They are the same guards, word for word: such a folder is sound, and a
/// directory holding one can be added.
#[test]
fn guards_written_with_windows_line_endings_are_geniuz_own() {
    let (tmp, reg) = setup();
    let sent = Registry::new(tmp.path().join("windows")).create("From Windows", "", None).unwrap();
    let dir = tmp.path().join("received");
    copy_dir(sent.db_path.parent().unwrap(), &dir.join("x"));
    let db = dir.join("x").join(DB_FILE);
    let conn = rusqlite::Connection::open(&db).unwrap();
    // Every trigger and view made again from the schema as that build carried it.
    let mut made: Vec<(String, String)> = conn
        .prepare("SELECT type, name FROM sqlite_master WHERE type IN ('trigger', 'view')")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .flatten()
        .collect();
    made.sort_by_key(|(kind, _)| kind != "trigger");
    for (kind, name) in &made {
        conn.execute_batch(&format!("DROP {} IF EXISTS \"{}\"", kind.to_uppercase(), name)).unwrap();
    }
    // (From a checkout that already has those endings, the schema has them: set to
    // plain line breaks first, so that each ends up with exactly one carriage return.)
    conn.execute_batch(&crate::db::SCHEMA.replace("\r\n", "\n").replace('\n', "\r\n")).unwrap();
    let with_cr: i64 = conn
        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND instr(sql, char(13)) > 0", [], |r| r.get(0))
        .unwrap();
    assert!(with_cr >= 3, "the triggers are stored with the endings they were written with ({with_cr})");
    drop(conn);

    let checked = check_file(&db).unwrap();
    assert!(checked.sound(), "{checked:?}");
    reg.add(&dir).unwrap();
    assert_eq!(reg.find(&sent.short_id()).unwrap().name, "From Windows");

    // A guard whose words were changed is still named, whatever its line endings.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch("DROP TRIGGER prevent_memory_delete;\r\nCREATE TRIGGER prevent_memory_delete BEFORE DELETE ON memories\r\nBEGIN\r\n  SELECT 1;\r\nEND;").unwrap();
    drop(conn);
    assert_eq!(check_file(&db).unwrap().guards_changed, ["prevent_memory_delete"]);
}

/// SQLite takes a table's name in either case, so one made as `Memories` is the table
/// Geniuz writes to, and a rule of its own in it is looked for the same.
#[test]
fn a_table_named_in_another_case_is_checked_for_rules_of_its_own() {
    let (tmp, reg) = setup();
    let (file, _) = exported(&tmp, "Cased", &[]);
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch(
        "DROP VIEW memory_full; DROP VIEW memory_gist; DROP VIEW memory_chains; DROP TABLE memories;
         CREATE TABLE Memories(memory_uuid TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL,
             created_at TEXT NOT NULL, parent_uuid TEXT, slot INTEGER NOT NULL DEFAULT 0 UNIQUE ON CONFLICT REPLACE);
         PRAGMA wal_checkpoint(TRUNCATE);",
    )
    .unwrap();
    drop(conn);
    let _ = std::fs::remove_file(format!("{}-wal", file.display()));
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("wasn't imported") && err.contains("says what to do on a conflict"), "{err}");
    assert_eq!(names(&reg).len(), 1);
}

#[cfg(unix)]
#[test]
fn a_dangling_link_where_the_folder_would_go_is_something_there() {
    let (tmp, reg) = setup();
    let (file, there) = exported(&tmp, "Linked", &[M1]);
    std::fs::create_dir_all(&reg.home).unwrap();
    let target = reg.home.join(there.uuid.to_uppercase());
    std::os::unix::fs::symlink(tmp.path().join("nowhere"), &target).unwrap();
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("already exists"), "{err}");
    assert!(std::fs::symlink_metadata(&target).unwrap().file_type().is_symlink(), "and it is left as it was");
}

#[cfg(unix)]
#[test]
fn unsaved_changes_are_seen_beside_a_file_whose_name_is_not_text() {
    use std::os::unix::ffi::OsStringExt;
    let (tmp, reg) = setup();
    let (file, _) = exported(&tmp, "Named", &[M1]);
    let odd = tmp.path().join(std::ffi::OsString::from_vec(b"caf\xe9.db".to_vec()));
    // Some file systems (APFS) refuse such a name; where one does, there is nothing to test.
    if std::fs::copy(&file, &odd).is_err() {
        return;
    }
    let mut wal = odd.clone().into_os_string();
    wal.push("-wal");
    std::fs::write(&wal, b"not yet in the main file").unwrap();
    let err = reg.import(&odd, None).unwrap_err();
    assert!(err.contains("unsaved changes"), "{err}");
}

/// cubic on #68.
#[test]
fn a_table_under_the_name_of_one_of_our_views_and_a_blocked_folders_name_are_refused() {
    let (tmp, reg) = setup();
    let (file, _) = exported(&tmp, "Shadow", &[M1]);
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch("DROP VIEW memory_chains; CREATE TABLE memory_chains (memory_uuid TEXT, gist TEXT); PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    drop(conn);
    let _ = std::fs::remove_file(format!("{}-wal", file.display()));
    let err = reg.import(&file, None).unwrap_err();
    assert!(err.contains("under the name memory_chains"), "{err}");

    // Two copies of one folder in reach: both blocked, and their name is not free.
    let shelf = tmp.path().join("shelf");
    let work = reg.create("Work", "", Some(&shelf)).unwrap();
    copy_dir(work.db_path.parent().unwrap(), &shelf.join("twin"));
    assert_eq!(reg.scan().blocked.len(), 2);
    let (other, _) = exported(&tmp, "work", &[M2]);
    let err = reg.import(&other, None).unwrap_err();
    assert!(err.contains("blocked") && err.contains("--as"), "{err}");
    // An archived folder's name is free: that is how a placeholder hands its name over.
    let (third, _) = exported(&tmp, "Held", &[M3]);
    reg.create("Held", "", None).unwrap();
    reg.archive("Held").unwrap();
    assert_eq!(reg.import(&third, None).unwrap().folder.name, "Held");
}

/// A copy an earlier move left behind must not be put in place because a later move
/// of the same folder, to somewhere else, closed the original.
#[test]
fn a_copy_that_lacks_memories_its_closed_original_holds_is_not_published() {
    let (tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    // What an interrupted move left: a copy without the record that it is final.
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    reg.remember_added(&dest).unwrap();
    let stale = dest.join(format!("{}{}", MOVING_PREFIX, work.uuid));
    copy_dir(work.db_path.parent().unwrap(), &stale);
    // Since then a memory was kept, and another move closed the original.
    add_memory(&work.db_path, M2);
    let conn = rusqlite::Connection::open(&work.db_path).unwrap();
    let sql = super::moving::fence_sql(&conn).unwrap();
    conn.execute_batch(&sql).unwrap();
    drop(conn);

    let scan = reg.scan();
    assert!(!dest.join(&work.uuid).exists(), "the stale copy was not put in place");
    assert!(stale.exists());
    assert_eq!(scan.pending_moves.len(), 1);
    assert_eq!(scan.pending_moves[0].file_name(), stale.file_name());
    assert!(work.db_path.exists(), "and the original was not retired for it");
}

/// Lemonade's read of the guard above: holding every memory doesn't make a copy the
/// one its original was closed for. Two moves, nothing kept between them.
#[test]
fn a_copy_from_another_move_is_not_published_even_when_it_holds_every_memory() {
    let (tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    for d in [&a, &b] {
        std::fs::create_dir_all(d).unwrap();
        reg.remember_added(d).unwrap();
    }
    // Move 1, to A, stopped before it closed the original.
    let at_a = a.join(format!("{}{}", MOVING_PREFIX, work.uuid));
    copy_dir(work.db_path.parent().unwrap(), &at_a);
    std::fs::write(at_a.join(MOVE_TOKEN), "first").unwrap();
    // Move 2, to B, stopped just after closing the original for its own copy.
    let at_b = b.join(format!("{}{}", MOVING_PREFIX, work.uuid));
    copy_dir(work.db_path.parent().unwrap(), &at_b);
    std::fs::write(at_b.join(MOVE_TOKEN), "second").unwrap();
    let conn = rusqlite::Connection::open(&work.db_path).unwrap();
    let sql = super::moving::fence_sql(&conn).unwrap();
    conn.execute_batch(&format!("INSERT OR REPLACE INTO _meta (key, value) VALUES ('{}', 'second');\n{}", KEY_MOVING_TO, sql)).unwrap();
    drop(conn);

    reg.scan();
    assert!(at_a.exists() && !a.join(&work.uuid).exists(), "the copy from the other move stays where it is");
    assert!(b.join(&work.uuid).join(DB_FILE).exists(), "the copy the original was closed for is put in place");
    assert!(!b.join(&work.uuid).join(MOVE_TOKEN).exists());
    // With the folder in use again, the other copy is set aside on the next look.
    let scan = reg.scan();
    assert!(!at_a.exists());
    assert!(scan.blocked.is_empty() && scan.pending_moves.is_empty());
    assert_eq!(canonical(&reg.find("Work").unwrap().db_path), canonical(&b.join(&work.uuid).join(DB_FILE)));
}

#[test]
fn a_real_move_across_drives_names_itself_and_an_older_closed_original_still_finishes() {
    let (tmp, reg) = setup();
    // What copy_then_retire writes, seen through an interruption after the original is closed.
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    let dir = work.db_path.parent().unwrap().to_path_buf();
    let lock = super::moving::quiesce(&work.db_path).unwrap();
    let retired = super::moving::copy_then_retire(&dir, &dest, &work, lock).unwrap();
    let conn = open_read_only(&retired.join(DB_FILE)).unwrap();
    let named = get_meta(&conn, KEY_MOVING_TO).expect("the closed original names its move");
    assert_eq!(named.len(), 32);
    assert!(dest.join(&work.uuid).join(DB_FILE).exists());
    assert!(!dest.join(&work.uuid).join(MOVE_TOKEN).exists(), "the published folder carries no trace of the move");

    // An original closed by an older Geniuz names no move: its copy still finishes, on its memories.
    let old = reg.create("Old", "", None).unwrap();
    add_memory(&old.db_path, M2);
    let d2 = tmp.path().join("d2");
    std::fs::create_dir_all(&d2).unwrap();
    reg.remember_added(&d2).unwrap();
    let copy = d2.join(format!("{}{}", MOVING_PREFIX, old.uuid));
    copy_dir(old.db_path.parent().unwrap(), &copy);
    let conn = rusqlite::Connection::open(&old.db_path).unwrap();
    let sql = super::moving::fence_sql(&conn).unwrap();
    conn.execute_batch(&sql).unwrap();
    drop(conn);
    reg.scan();
    assert!(d2.join(&old.uuid).join(DB_FILE).exists());
}

/// cubic on #68: the copy's bookkeeping files share a directory with whatever else the
/// folder's directory holds.
#[test]
fn a_folder_holding_a_file_with_one_of_the_move_names_is_not_moved() {
    let (tmp, reg) = setup();
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    for name in [MOVE_OWNER, MOVE_COMMITTED, MOVE_TOKEN] {
        let work = reg.create(&format!("Work {}", name), "", None).unwrap();
        add_memory(&work.db_path, M1);
        let dir = work.db_path.parent().unwrap().to_path_buf();
        std::fs::write(dir.join(name), b"the person's own file").unwrap();
        let lock = super::moving::quiesce(&work.db_path).unwrap();
        let err = super::moving::copy_then_retire(&dir, &dest, &work, lock).unwrap_err();
        assert!(err.contains(name) && err.contains("Nothing was moved"), "{err}");
        assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"the person's own file");
        assert!(!dest.join(format!("{}{}", MOVING_PREFIX, work.uuid)).exists(), "no copy was started");
        assert_eq!(reg.find(&work.uuid).unwrap().stats().unwrap().0, 1, "and the folder is still in use where it was");
    }
}

/// A folder holding a directory is refused before a copy is started, as one holding a
/// file with a move's name is: a copy left on the other drive would go unsaid.
#[test]
fn a_folder_holding_a_directory_is_not_moved_and_no_copy_is_started() {
    let (tmp, reg) = setup();
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let dir = work.db_path.parent().unwrap().to_path_buf();
    std::fs::create_dir(dir.join("zz-sub")).unwrap();
    let lock = super::moving::quiesce(&work.db_path).unwrap();
    let err = super::moving::copy_then_retire(&dir, &dest, &work, lock).unwrap_err();
    assert!(err.contains("other than files"), "{err}");
    assert!(!dest.join(format!("{}{}", MOVING_PREFIX, work.uuid)).exists(), "no copy was started");
}

/// A copy across drives that fails part-way says where the copy it left is, and where
/// the next scan sets it aside. (Unix only: a file its owner can't read is how the copy
/// is made to fail; run as root, nothing stops it.)
#[cfg(unix)]
#[test]
fn a_copy_that_fails_part_way_says_where_it_was_left() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let dir = work.db_path.parent().unwrap().to_path_buf();
    let unreadable = dir.join("notes.txt");
    std::fs::write(&unreadable, b"x").unwrap();
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&unreadable).is_ok() {
        return;
    }
    let lock = super::moving::quiesce(&work.db_path).unwrap();
    let err = super::moving::copy_then_retire(&dir, &dest, &work, lock).unwrap_err();
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o600)).unwrap();
    let staging = dest.join(format!("{}{}", MOVING_PREFIX, work.uuid));
    assert!(staging.exists());
    assert!(err.contains("Couldn't copy") && err.contains(&*staging.display().to_string()), "{err}");
    assert!(err.contains(&*dest.join(ARCHIVE_DIR).display().to_string()), "{err}");
}

/// A move that fails before anything reached the destination takes the destination off
/// the list again when the move put it there: left on, it would read as out of reach.
/// (Unix only: a file its owner can't write is how the move is made to fail.)
#[cfg(unix)]
#[test]
fn a_move_that_fails_before_anything_is_copied_leaves_the_list_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let source = tmp.path().join("source");
    let work = reg.create("Work", "", Some(&source)).unwrap();
    std::fs::set_permissions(&work.db_path, std::fs::Permissions::from_mode(0o444)).unwrap();
    let dest = tmp.path().join("dest");
    let err = reg.relocate("Work", &dest).unwrap_err();
    std::fs::set_permissions(&work.db_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(err.contains("can't write"), "{err}");
    let listed: Vec<_> = reg.added().iter().map(|d| canonical(d)).collect();
    assert_eq!(listed, [canonical(&source)]);
}

/// A folder whose file can't be opened is named with the reason, not left out without
/// a word. Another program's database, which is no folder, still says nothing.
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_opened_is_named_with_its_reason() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    let added = tmp.path().join("added");
    std::fs::create_dir_all(added.join("Other")).unwrap();
    Connection::open(added.join("Other").join(DB_FILE)).unwrap()
        .execute_batch("CREATE TABLE notes (body TEXT);").unwrap();
    std::fs::create_dir_all(added.join("Broken")).unwrap();
    std::fs::write(added.join("Broken").join(DB_FILE), vec![7u8; 4096]).unwrap();
    reg.remember_added(&added).unwrap();
    std::fs::set_permissions(&work.db_path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&work.db_path).is_ok() {
        return; // Run by someone whom permissions don't stop: nothing to see here.
    }
    let scan = reg.scan();
    std::fs::set_permissions(&work.db_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(scan.folders.len(), 1, "only the first folder can be listed");
    let [(db, why), (broken, broken_why)] = scan.unreadable.as_slice() else { panic!("{:?}", scan.unreadable) };
    assert_eq!(canonical(db), canonical(&work.db_path), "the folder is named, not another program's database");
    assert!(why.contains(&*work.db_path.to_string_lossy()) && why.contains("unable to open"), "{why}");
    assert_eq!(canonical(broken), canonical(&added.join("Broken").join(DB_FILE)));
    assert!(broken_why.contains("not a database"), "{broken_why}");
    // A listing across every folder names both by path, with reasons that don't repeat it.
    let missed = not_searched(&scan);
    let reason = |db: &PathBuf| missed.iter().find(|(name, _)| *name == db.display().to_string()).map(|(_, why)| why.clone());
    let why = reason(db).unwrap_or_else(|| panic!("{:?}", missed));
    assert!(why.starts_with("can't be opened: ") && !why.contains(DB_FILE), "{why}");
    let why = reason(broken).unwrap_or_else(|| panic!("{:?}", missed));
    assert!(why.starts_with("can't be read: ") && !why.contains(DB_FILE), "{why}");
}

/// When the first folder can't be opened, backfill --all says why, not that it can't be
/// reached: it names the file with the words every listing across folders uses for it.
#[test]
fn backfill_all_gives_the_first_folders_own_reason() {
    let (_tmp, reg) = setup();
    Connection::open(reg.home.join("station.db")).unwrap()
        .execute_batch("CREATE TABLE signals (signal_uuid TEXT);").unwrap();
    let report = backfill_all(&reg);
    let [(place, why)] = report.skipped.as_slice() else { panic!("{:?}", report.skipped) };
    assert_eq!(place, &reg.home.join("station.db").display().to_string());
    assert_eq!(why, crate::folders::across::OLD_FORMAT);
    assert!(!why.contains("can't be reached"), "{why}");
}

// ---- a listing that remembers ---------------------------------------------------------

/// How many folder files this thread has opened to read so far.
fn opened() -> usize {
    identity::OPENED.with(|n| n.get())
}

/// Give every folder's file, and its log if it has one, a time a minute in the past: a
/// file written a moment ago is read again each time, by design.
fn let_a_minute_pass(reg: &Registry) {
    for f in reg.scan().folders {
        let mut wal = f.db_path.as_os_str().to_owned();
        wal.push("-wal");
        for p in [f.db_path.clone(), PathBuf::from(wal)] {
            if let Ok(file) = std::fs::File::options().write(true).open(&p) {
                file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
            }
        }
    }
}

/// The names and counts a window would show, read through `seen`.
fn listed(reg: &Registry, seen: &mut Remembered) -> Vec<(String, i64)> {
    let scan = reg.scan_remembering(seen);
    scan.folders.iter().map(|f| (f.name.clone(), seen.stats(f).unwrap().0)).collect()
}

/// A window lists its folders while another of its threads may have one open: keeping a
/// memory, or filling in what search needs. On Mac and Linux, closing a file gives up
/// every lock the program holds on it, SQLite's among them, so a listing that remembers
/// opens a folder's file, its log and its index only through SQLite. With the locks
/// gone, another program closing the folder would take itself for the last and remove
/// the log still in use.
#[cfg(unix)]
#[test]
fn a_listing_that_remembers_leaves_sqlites_lock_on_a_folder_this_program_has_open() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    let open = rusqlite::Connection::open(&work.db_path).unwrap();
    let _: i64 = open.query_row("SELECT count(*) FROM memories", [], |r| r.get(0)).unwrap();
    let locked = |db: &Path| remembered::locked_by_this_program(db) && remembered::index_locked_by_this_program(db);
    assert!(locked(&work.db_path), "an open folder is locked");
    let mut seen = Remembered::default();
    for pass in 1..=3 {
        listed(&reg, &mut seen);
        assert!(remembered::locked_by_this_program(&work.db_path), "listing {} gave up the lock on an open folder's file", pass);
        assert!(remembered::index_locked_by_this_program(&work.db_path), "listing {} gave up the lock on an open folder's index", pass);
    }
    drop(open);

    // The list of archived folders goes the same way.
    reg.create("Old", "", None).unwrap();
    reg.archive("Old").unwrap();
    let [old] = reg.archived_remembering(&mut seen).try_into().unwrap_or_else(|v: Vec<Folder>| panic!("{} archived folders", v.len()));
    let open = rusqlite::Connection::open(&old.db_path).unwrap();
    let _: i64 = open.query_row("SELECT count(*) FROM memories", [], |r| r.get(0)).unwrap();
    assert!(locked(&old.db_path), "an open archived folder is locked");
    for pass in 1..=3 {
        reg.archived_remembering(&mut seen);
        assert!(locked(&old.db_path), "archived listing {} gave up a lock on an open archived folder", pass);
    }
}

/// A folder's directory can be one that others write in (an added directory on a shared
/// drive). Something there under the log's name that is not a file, such as a pipe
/// nobody writes to, is not read: reading it would wait for ever, and the window's
/// folder list with it. (Unix only: a pipe has no place in a directory on Windows.)
#[cfg(unix)]
#[test]
fn a_pipe_where_a_folders_log_would_be_does_not_stop_a_listing_that_remembers() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let pipe = PathBuf::from(format!("{}-wal", work.db_path.display()));
    let _ = std::fs::remove_file(&pipe);
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    if !made.is_ok_and(|s| s.success()) {
        return;
    }
    let (done, waiting) = std::sync::mpsc::channel();
    let home = reg.home.clone();
    std::thread::spawn(move || {
        let reg = Registry::new(home);
        let scan = reg.scan_remembering(&mut Remembered::default());
        let _ = done.send(scan.folders.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
    });
    let got = waiting.recv_timeout(std::time::Duration::from_secs(10));
    // Whatever happened, a reader left waiting on the pipe is let go.
    let _ = std::fs::OpenOptions::new().read(true).write(true).open(&pipe);
    let names = got.expect("the listing came back");
    // The folder with the pipe beside it is still listed, with the first folder.
    assert_eq!(names, ["My memory", "Work"]);
}

/// The desktop window lists the folders every 15 seconds. Opening a folder's file
/// rewrites the index beside it, so a list that opened them all wrote to disk for
/// every folder, every time, with nothing changed. A listing that remembers opens
/// only the files that changed, and still shows every change.
#[test]
fn a_listing_that_remembers_opens_only_the_folders_that_changed() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    reg.create("Play", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let mut seen = Remembered::default();

    // The first listing reads everything, and reading may leave an empty log beside a
    // file that had none, so the one after it reads again and is the one that is kept.
    let first = listed(&reg, &mut seen);
    assert_eq!(first, [("My memory".to_string(), 0), ("Play".to_string(), 0), ("Work".to_string(), 1)]);
    let_a_minute_pass(&reg);
    assert_eq!(listed(&reg, &mut seen), first);
    let_a_minute_pass(&reg);
    assert_eq!(listed(&reg, &mut seen), first);

    // Nothing has changed: the same list, and the only file opened is the first
    // folder's, once a listing, where every scan makes sure it has its identity.
    let before = opened();
    assert_eq!(listed(&reg, &mut seen), first);
    assert_eq!(listed(&reg, &mut seen), first);
    assert_eq!(opened() - before, 2, "a folder's file was opened though none had changed");

    // One folder gains a memory: it alone is opened besides, once for what it is and
    // once for its count, and the list shows the new count.
    add_memory(&work.db_path, M2);
    let before = opened();
    let now = listed(&reg, &mut seen);
    assert_eq!(now, [("My memory".to_string(), 0), ("Play".to_string(), 0), ("Work".to_string(), 2)]);
    assert_eq!(opened() - before, 1 + 2, "only the folder that changed is opened");

    // A new name shows in the next listing, and so does a folder made since.
    reg.rename("Play", "Rest").unwrap();
    reg.create("Later", "", None).unwrap();
    let names: Vec<String> = listed(&reg, &mut seen).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["Later", "My memory", "Rest", "Work"]);

    // The plain scan is as it was: it opens every file, every time.
    let before = opened();
    assert_eq!(reg.scan().folders.len(), 4);
    assert_eq!(opened() - before, 1 + 4);
}

/// A listing that remembers leaves the index beside an unchanged folder untouched:
/// that write is what this is for. The index is a file where SQLite maps one; its time
/// is set a minute back, so a rewrite shows whatever the file system's clock.
#[cfg(unix)]
#[test]
fn a_listing_that_remembers_does_not_rewrite_an_unchanged_folders_index() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    add_memory(&work.db_path, M1);
    let mut seen = Remembered::default();
    listed(&reg, &mut seen);
    for _ in 0..2 {
        let_a_minute_pass(&reg);
        listed(&reg, &mut seen);
    }
    let shm = PathBuf::from(format!("{}-shm", work.db_path.display()));
    let written = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).unwrap();
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    std::fs::File::options().write(true).open(&shm).expect("an index beside the file").set_modified(then).unwrap();
    let before = written(&shm);
    listed(&reg, &mut seen);
    assert_eq!(written(&shm), before, "the index beside an unchanged folder was rewritten");
    // The plain scan does rewrite it, which is the cost this avoids.
    reg.scan();
    assert_ne!(written(&shm), before, "the plain scan no longer rewrites the index: this test proves nothing");
}

/// Whatever else changes shows in the next listing that remembers, as it does in the
/// plain one: a description, two keeps one straight after the other, an archive and a
/// restore, a second copy of a folder, and a file that can no longer be read.
#[test]
fn whatever_changes_shows_in_the_next_listing_that_remembers() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    // Used where a file's permissions can be taken away, which is not on Windows.
    #[cfg_attr(not(unix), allow(unused_variables))]
    let play = reg.create("Play", "", None).unwrap();
    let mut seen = Remembered::default();
    listed(&reg, &mut seen);
    for _ in 0..2 {
        let_a_minute_pass(&reg);
        listed(&reg, &mut seen);
    }
    let names = |seen: &mut Remembered| reg.scan_remembering(seen).folders.into_iter().map(|f| f.name).collect::<Vec<_>>();
    let count_of = |seen: &mut Remembered, name: &str| listed(&reg, seen).into_iter().find(|(n, _)| n == name).map(|(_, c)| c);

    reg.describe("Work", "notes from work").unwrap();
    let scan = reg.scan_remembering(&mut seen);
    assert_eq!(scan.folders.iter().find(|f| f.name == "Work").unwrap().description, "notes from work");

    // Two keeps with a listing between them: a file written a moment ago is not kept,
    // so the second shows as the first did.
    add_memory(&work.db_path, M1);
    assert_eq!(count_of(&mut seen, "Work"), Some(1));
    add_memory(&work.db_path, M2);
    assert_eq!(count_of(&mut seen, "Work"), Some(2));

    // Archived: out of the list and into the archive. Restored: back, with what it holds.
    let_a_minute_pass(&reg);
    listed(&reg, &mut seen);
    reg.archive("Play").unwrap();
    assert_eq!(names(&mut seen), ["My memory", "Work"]);
    assert_eq!(reg.archived_remembering(&mut seen).iter().map(|f| f.name.clone()).collect::<Vec<_>>(), ["Play"]);
    reg.restore("Play").unwrap();
    assert_eq!(names(&mut seen), ["My memory", "Play", "Work"]);
    assert!(reg.archived_remembering(&mut seen).is_empty());

    // A second copy of a folder appears beside it: both are blocked, neither listed.
    let_a_minute_pass(&reg);
    listed(&reg, &mut seen);
    copy_dir(work.db_path.parent().unwrap(), &reg.home.join("a-copy-of-work"));
    let scan = reg.scan_remembering(&mut seen);
    assert_eq!(scan.blocked.len(), 2);
    assert_eq!(scan.folders.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["My memory", "Play"]);
    assert_eq!(scan.blocked.len(), reg.scan().blocked.len());

    // A file that can no longer be read is named as that, not shown as a folder.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let_a_minute_pass(&reg);
        listed(&reg, &mut seen);
        std::fs::set_permissions(&play.db_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads anything, and then there is nothing to see.
        if std::fs::File::open(&play.db_path).is_err() {
            let scan = reg.scan_remembering(&mut seen);
            assert!(scan.folders.iter().all(|f| f.name != "Play"), "a file that can't be read is still listed as a folder");
            assert!(scan.unreadable.iter().any(|(p, _)| *p == play.db_path));
        }
        std::fs::set_permissions(&play.db_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

/// A lookup that remembers answers as the plain one does, whatever is asked and
/// whatever state the folders are in: by ID, by short ID, by name in any case, for a
/// folder that isn't there, after a change, and for a folder with two copies.
#[test]
fn a_lookup_that_remembers_answers_as_the_plain_one_does() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    let play = reg.create("Play", "", None).unwrap();
    let mut seen = Remembered::default();
    let same = |seen: &mut Remembered, what: &str| {
        for q in [work.uuid.as_str(), &work.short_id(), &work.short_id().to_lowercase(), "work", " Work ", "Play", &play.uuid, "Nothing", "0000000A", ""] {
            assert_eq!(reg.find_remembering(q, seen), reg.find(q), "{what}: asked for {q:?}");
        }
    };
    same(&mut seen, "new folders");
    for _ in 0..2 {
        let_a_minute_pass(&reg);
        same(&mut seen, "folders at rest");
    }
    assert_eq!(reg.find_remembering(&work.uuid, &mut seen).unwrap(), work);

    reg.describe("Work", "notes from work").unwrap();
    assert_eq!(reg.find_remembering(&work.uuid, &mut seen).unwrap().description, "notes from work");
    reg.rename("Play", "Rest").unwrap();
    assert_eq!(reg.find_remembering("rest", &mut seen).unwrap().uuid, play.uuid);
    assert!(reg.find_remembering("Play", &mut seen).unwrap_err().starts_with("No folder called \"Play\""));

    // Two copies: neither is found, and the reason is the plain lookup's.
    let_a_minute_pass(&reg);
    same(&mut seen, "before a second copy");
    copy_dir(work.db_path.parent().unwrap(), &reg.home.join("a-copy-of-work"));
    let refused = reg.find_remembering(&work.uuid, &mut seen).unwrap_err();
    assert!(refused.contains("Move one of them out of Geniuz's reach first"), "{refused}");
    same(&mut seen, "a folder with two copies");
}

/// The newest memories of every folder come together, newest first, each with its
/// folder and the count of everything; a folder whose newest is older than what was
/// found is not opened; and long words are cut to what was asked for.
#[test]
fn the_newest_of_every_folder_are_read_together_and_a_folder_too_old_to_matter_stays_closed() {
    let (_tmp, reg) = setup();
    let a = reg.create("Alpha", "", None).unwrap();
    let b = reg.create("Beta", "", None).unwrap();
    let old = reg.create("Old", "", None).unwrap();
    reg.create("Empty", "", None).unwrap();
    let open = |f: &Folder| crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap();
    let put = |f: &Folder, at: &str, text: &str| {
        open(f).keep_at_for_tests(text, text, None, Some(at), None).unwrap();
    };
    put(&a, "2026-03-01 09:00:00", "a1");
    put(&b, "2026-03-02 09:00:00", "b1");
    put(&a, "2026-03-03 09:00:00", "a2");
    put(&b, "2026-03-04 09:00:00", "b2");
    put(&a, "2026-03-05 09:00:00", "a3");
    put(&old, "2025-01-01 09:00:00", "o1");
    put(&old, "2025-01-02 09:00:00", "o2");
    let mut seen = Remembered::default();
    let gists = |n: &Newest| n.hits.iter().map(|h| format!("{}:{}", h.folder.name, h.entry.gist)).collect::<Vec<_>>();

    let all = newest_across(&reg, &mut seen, 10, 100);
    assert_eq!(gists(&all), ["Alpha:a3", "Beta:b2", "Alpha:a2", "Beta:b1", "Alpha:a1", "Old:o2", "Old:o1"]);
    assert_eq!((all.memories, all.folders), (7, 3), "the folders with nothing in them are not counted");
    assert!(all.skipped.is_empty());
    assert_eq!(all.hits[0].entry.content.as_deref(), Some("a3"), "each comes with its words");
    assert_eq!(all.hits[0].folder.uuid, a.uuid);

    let three = newest_across(&reg, &mut seen, 3, 100);
    assert_eq!(gists(&three), ["Alpha:a3", "Beta:b2", "Alpha:a2"]);
    assert_eq!((three.memories, three.folders), (7, 3), "the count is of everything, not of what is shown");
    assert!(newest_across(&reg, &mut seen, 0, 100).hits.is_empty());
    assert_eq!(gists(&newest_across(&reg, &mut seen, 1, 100)), ["Alpha:a3"]);

    // A folder whose newest is older than the oldest found is left closed: the index
    // beside its file is not rewritten, as it is whenever the file is opened.
    for _ in 0..2 {
        let_a_minute_pass(&reg);
        newest_across(&reg, &mut seen, 3, 100);
    }
    #[cfg(unix)]
    {
        let shm = PathBuf::from(format!("{}-shm", old.db_path.display()));
        let written = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(&shm).expect("an index beside the file").set_modified(then).unwrap();
        let before = written(&shm);
        assert!(before.is_some());
        assert_eq!(gists(&newest_across(&reg, &mut seen, 3, 100)), ["Alpha:a3", "Beta:b2", "Alpha:a2"]);
        assert_eq!(written(&shm), before, "a folder too old to matter was opened");
        // With room for what it holds, it is read.
        assert_eq!(newest_across(&reg, &mut seen, 10, 100).hits.len(), 7);
        assert_ne!(written(&shm), before, "reading a folder no longer touches its index: this test proves nothing");
    }

    // Two kept in the same second: both are found, whichever folder is read first.
    put(&a, "2026-04-01 12:00:00", "tie-a");
    put(&b, "2026-04-01 12:00:00", "tie-b");
    assert_eq!(gists(&newest_across(&reg, &mut seen, 2, 100)), ["Alpha:tie-a", "Beta:tie-b"]);
    assert_eq!(gists(&newest_across(&reg, &mut seen, 3, 100)), ["Alpha:tie-a", "Beta:tie-b", "Alpha:a3"]);

    // Words longer than asked for are cut, and marked as cut; shorter ones are whole.
    put(&b, "2026-05-01 12:00:00", "one two three four five six seven");
    let cut = newest_across(&reg, &mut seen, 1, 13);
    assert_eq!(cut.hits[0].entry.content.as_deref(), Some("one two three…"));
    let whole = newest_across(&reg, &mut seen, 1, 100);
    assert_eq!(whole.hits[0].entry.content.as_deref(), Some("one two three four five six seven"));
    let exactly = newest_across(&reg, &mut seen, 1, "one two three four five six seven".len());
    assert_eq!(exactly.hits[0].entry.content.as_deref(), Some("one two three four five six seven"), "words as long as asked for are whole");
    assert_eq!(whole.memories, 10);
}

/// The list goes on from where a page ended: the next memories, each once, however many
/// were kept in the second the page ended at, in one folder or in several.
#[test]
fn the_page_after_a_page_goes_on_from_where_it_ended_and_shows_each_memory_once() {
    let (_tmp, reg) = setup();
    let a = reg.create("Alpha", "", None).unwrap();
    let b = reg.create("Beta", "", None).unwrap();
    let open = |f: &Folder| crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap();
    let put = |f: &Folder, at: &str, text: &str| {
        open(f).keep_at_for_tests(text, text, None, Some(at), None).unwrap();
    };
    put(&a, "2026-03-01 09:00:00", "a1");
    put(&b, "2026-03-02 09:00:00", "b1");
    // Four kept in one second, two in each folder.
    put(&a, "2026-03-03 09:00:00", "a2");
    put(&a, "2026-03-03 09:00:00", "a3");
    put(&b, "2026-03-03 09:00:00", "b2");
    put(&b, "2026-03-03 09:00:00", "b3");
    put(&a, "2026-03-05 09:00:00", "a4");
    let mut seen = Remembered::default();
    let written = last_written(&reg, &mut seen);
    assert_eq!((written.memories, written.folders()), (7, 2));

    // Every page size walks the whole list: nothing twice, nothing left out, and the
    // order within the list is by time, newest first.
    for size in 1..=8 {
        let mut all: Vec<Hit> = Vec::new();
        for page in 0.. {
            assert!(page < 20, "pages of {size} never end");
            let last_at = all.last().map(|h| h.entry.created_at.clone());
            let shown: Vec<String> = all.iter().filter(|h| Some(&h.entry.created_at) == last_at.as_ref()).map(|h| h.entry.memory_uuid.clone()).collect();
            let after = last_at.as_deref().map(|at| After { at, shown: &shown });
            let next = newest_of(&written, after.as_ref(), size, 100);
            assert!(next.hits.len() <= size);
            assert_eq!(next.memories, 7, "the count is of everything on every page");
            if next.hits.is_empty() {
                break;
            }
            all.extend(next.hits);
        }
        let mut gists: Vec<&str> = all.iter().map(|h| h.entry.gist.as_str()).collect();
        assert_eq!(gists.len(), 7, "pages of {size}: {gists:?}");
        let times: Vec<&str> = all.iter().map(|h| h.entry.created_at.as_str()).collect();
        assert!(times.windows(2).all(|w| w[0] >= w[1]), "pages of {size}: {times:?}");
        gists.sort_unstable();
        assert_eq!(gists, ["a1", "a2", "a3", "a4", "b1", "b2", "b3"], "pages of {size}");
    }
    // The page after the last memory is empty, and a page asked for from before any
    // memory is too.
    let none: [String; 0] = [];
    assert!(newest_of(&written, Some(&After { at: "2020-01-01 00:00:00", shown: &none }), 5, 100).hits.is_empty());
    // An ID that is not on the page takes nothing away.
    let stranger = ["no-such-memory".to_string()];
    assert_eq!(newest_of(&written, Some(&After { at: "2026-03-05 09:00:00", shown: &stranger }), 5, 100).hits.len(), 5);
}

/// A file that took a folder's place after the folders were listed is not read as that
/// folder: the folder is named as one that couldn't be read, and what the file holds is
/// not shown under its name.
#[test]
fn a_file_that_took_a_folders_place_is_not_read_as_that_folder() {
    let (_tmp, reg) = setup();
    let a = reg.create("Alpha", "", None).unwrap();
    let b = reg.create("Beta", "", None).unwrap();
    let open = |f: &Folder| crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap();
    open(&a).keep_at_for_tests("a1", "a1", None, Some("2026-03-01 09:00:00"), None).unwrap();
    open(&b).keep_at_for_tests("b1", "b1", None, Some("2026-03-02 09:00:00"), None).unwrap();
    let mut seen = Remembered::default();
    let written = last_written(&reg, &mut seen);
    let gists = |n: &Newest| n.hits.iter().map(|h| format!("{}:{}", h.folder.name, h.entry.gist)).collect::<Vec<_>>();
    assert_eq!(gists(&newest_of(&written, None, 10, 100)), ["Beta:b1", "Alpha:a1"]);

    // Beta's file is put where Alpha's was, with nothing beside it.
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{}", a.db_path.display(), ext));
    }
    std::fs::copy(&b.db_path, &a.db_path).unwrap();
    let after = newest_of(&written, None, 10, 100);
    assert_eq!(gists(&after), ["Beta:b1"], "what Beta's file holds was shown under Alpha's name");
    assert_eq!(after.skipped, ["Alpha"]);
    // A folder that has gone altogether is named the same way.
    std::fs::remove_file(&a.db_path).unwrap();
    let gone = newest_of(&written, None, 10, 100);
    assert_eq!(gists(&gone), ["Beta:b1"]);
    assert_eq!(gone.skipped, ["Alpha"]);
}

/// A folder whose memories can't be counted is named as one that couldn't be read, and
/// is not passed over without a word.
#[test]
fn a_folder_whose_count_cant_be_read_is_named() {
    let (_tmp, reg) = setup();
    let a = reg.create("Alpha", "", None).unwrap();
    let b = reg.create("Beta", "", None).unwrap();
    let open = |f: &Folder| crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap();
    open(&a).keep_at_for_tests("a1", "a1", None, Some("2026-03-01 09:00:00"), None).unwrap();
    open(&b).keep_at_for_tests("b1", "b1", None, Some("2026-03-02 09:00:00"), None).unwrap();
    let mut seen = Remembered::default();
    assert!(newest_across(&reg, &mut seen, 10, 100).skipped.is_empty());
    // Still a folder (its name and ID are there), with its memories out of reach.
    Connection::open(&b.db_path).unwrap().execute_batch("ALTER TABLE memories RENAME TO out_of_reach").unwrap();
    let written = last_written(&reg, &mut seen);
    assert_eq!(written.unread, ["Beta"]);
    assert_eq!((written.memories, written.folders()), (1, 1), "only what could be counted is counted");
    let found = newest_of(&written, None, 10, 100);
    assert_eq!(found.hits.iter().map(|h| h.entry.gist.as_str()).collect::<Vec<_>>(), ["a1"]);
    assert_eq!(found.skipped, ["Beta"]);
}

/// Archived folders are listed beside the ones in use, and are remembered the same way.
#[test]
fn archived_folders_are_remembered_too() {
    let (_tmp, reg) = setup();
    reg.create("Old", "", None).unwrap();
    reg.archive("Old").unwrap();
    let mut seen = Remembered::default();
    assert_eq!(reg.archived_remembering(&mut seen).len(), 1);
    for _ in 0..2 {
        for f in reg.archived() {
            let file = std::fs::File::options().write(true).open(&f.db_path).unwrap();
            file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
            let wal = PathBuf::from(format!("{}-wal", f.db_path.display()));
            if let Ok(w) = std::fs::File::options().write(true).open(&wal) {
                w.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
            }
        }
        assert_eq!(reg.archived_remembering(&mut seen).len(), 1);
    }
    let before = opened();
    assert_eq!(reg.archived_remembering(&mut seen)[0].name, "Old");
    assert_eq!(opened(), before, "an archived folder's file was opened though it had not changed");
}


/// The terminal app and the MCP server keep a folder's file open for as long as they
/// run. Once the log has been begun again, their commits are written over it in place
/// and its length stays as it was, so the time by the file's path is what says a
/// commit happened. This makes one, with the file held open, and looks.
#[test]
fn a_commit_by_a_program_that_keeps_the_file_open_changes_the_stamp() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    let wal = PathBuf::from(format!("{}-wal", work.db_path.display()));
    let writer = Connection::open(&work.db_path).unwrap();
    let keep = |n: usize| {
        writer
            .execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [format!("{n:08}-2222-3333-4444-555555555555")])
            .unwrap();
    };
    (0..12).for_each(&keep);
    // Begin the log again: the next commit starts at its beginning, and the file is not cut.
    writer.query_row("PRAGMA wal_checkpoint(RESTART)", [], |_| Ok(())).unwrap();
    keep(12);
    let length = std::fs::metadata(&wal).unwrap().len();
    assert!(length > 0, "this file is not in write-ahead mode, so the test proves nothing");

    // A minute passes with nothing written, then one more commit through the open file.
    for p in [&work.db_path, &wal] {
        let file = std::fs::File::options().write(true).open(p).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
    }
    let before = remembered::Stamp::of(&work.db_path);
    keep(13);
    assert_eq!(std::fs::metadata(&wal).unwrap().len(), length, "the commit was to be written over the log in place");
    assert_ne!(before, remembered::Stamp::of(&work.db_path), "a commit left the stamp as it was");

    // And a listing that remembers shows it: the count was read before, and is read again.
    let mut seen = Remembered::default();
    let count = |seen: &mut Remembered| seen.stats(&reg.find("Work").unwrap()).unwrap().0;
    assert_eq!(count(&mut seen), 14);
    for p in [&work.db_path, &wal] {
        let file = std::fs::File::options().write(true).open(p).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
    }
    assert_eq!(count(&mut seen), 14);
    keep(14);
    assert_eq!(count(&mut seen), 15);
}

/// A data directory made by 5.3.1 or later has no first folder: none is made, and a read
/// that names no folder is told so, for each surface to answer in its own terms.
#[test]
fn a_fresh_data_directory_has_no_first_folder_and_a_read_must_name_one() {
    let (_tmp, reg) = setup_fresh();
    assert!(reg.scan().folders.is_empty());
    assert!(!reg.home.join(DB_FILE).exists());
    assert_eq!(reg.resolve(None, None, None).unwrap_err(), NO_FOLDER_NAMED);
    let work = reg.create("Work", "", None).unwrap();
    assert_eq!(reg.resolve(None, None, None).unwrap_err(), NO_FOLDER_NAMED, "a folder made later is not the first");
    assert_eq!(reg.resolve(Some("Work"), None, None).unwrap(), work.db_path);
    assert!(!reg.home.join(DB_FILE).exists(), "and still none is made");
}

/// The first folder stays where a Geniuz before 5.3.1 put it, through everything 5.3.1
/// does with it: a scan, a read that names no folder, a keep, a list. Nothing is made
/// beside it: no note, no link, no directory of its own. It is renamed, moved or linked
/// by nothing (see first.rs for why).
#[test]
fn the_first_folder_stays_at_the_root_through_a_scan_a_keep_a_read_and_a_list() {
    let (_tmp, reg) = setup();
    let root = reg.home.join(DB_FILE);
    let id = read_identity(&root).unwrap().uuid;
    let before: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten().map(|e| e.file_name()).collect();
    for _ in 0..2 {
        let scan = reg.scan();
        assert_eq!(scan.folders.len(), 1);
        assert_eq!(scan.folders[0].db_path, root);
        assert_eq!(reg.resolve(None, None, None).unwrap(), root);
        let db = open_found(|| reg.find(DEFAULT_NAME).map(Found::from)).unwrap();
        db.keep("kept by 5.3.1", "kept", None).unwrap();
        drop(db);
    }
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file(), "a plain file, where it was");
    assert_eq!(read_identity(&root).unwrap().uuid, id);
    assert_eq!(read_identity(&root).unwrap().name, DEFAULT_NAME);
    assert_eq!(memory_ids(&root).len(), 2);
    let mut after: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten().map(|e| e.file_name()).collect();
    // A keep's -wal and -shm beside the file, and the folders' lock, are all that can appear.
    after.retain(|n| !before.contains(n) && !["memory.db-wal", "memory.db-shm", "registry.lock"].contains(&n.to_string_lossy().as_ref()));
    assert!(after.is_empty(), "made beside it: {after:?}");
    assert!(!reg.home.join(&id).exists());
    // And, as before 5.3.1, it can't be archived or moved.
    assert!(reg.archive(DEFAULT_NAME).is_err());
    assert!(root.is_file());
}

/// The first folder found twice, as two copies, is refused with that reason.
#[test]
fn a_first_folder_with_two_copies_says_so() {
    let (_tmp, reg) = setup();
    let first = reg.resolve(None, None, None).unwrap();
    std::fs::create_dir_all(reg.home.join("backup-copy")).unwrap();
    std::fs::copy(&first, reg.home.join("backup-copy").join(DB_FILE)).unwrap();
    let err = reg.resolve(None, None, None).unwrap_err();
    assert!(err.starts_with("Your first folder has two copies"), "{err}");
    assert!(err.contains("backup-copy"), "{err}");
}

/// A root memory.db that can't be identified (empty, or another program's) is refused
/// with the reason, as before 5.3.1, and is not made into a folder or changed.
#[test]
fn a_root_file_that_cant_be_identified_is_refused_with_the_reason_and_left_alone() {
    let (_tmp, reg) = setup_fresh();
    let db = reg.home.join(DB_FILE);
    std::fs::write(&db, b"").unwrap();
    let err = reg.resolve(None, None, None).unwrap_err();
    assert!(err.contains("Couldn't identify") && err.contains("memory.db"), "{err}");
    assert_eq!(std::fs::metadata(&db).unwrap().len(), 0, "nothing written into it");
    assert!(reg.scan().folders.is_empty());
    assert_eq!(reg.resolve(None, None, None).unwrap_err(), err, "and the same again");

    let (_tmp, reg) = setup_fresh();
    let db = reg.home.join(DB_FILE);
    Connection::open(&db).unwrap().execute_batch("CREATE TABLE orders (id INTEGER);").unwrap();
    let err = reg.resolve(None, None, None).unwrap_err();
    assert!(err.contains("Couldn't identify"), "{err}");
    assert!(reg.scan().folders.is_empty());
}

/// What is opened is the folder that was found: a file another program put at the place
/// the folder left is not taken for it. The folder is looked for again, and opened where
/// it went; if it can't be found, the open is refused and nothing is opened.
#[test]
fn a_folder_is_opened_only_if_it_is_the_one_found() {
    let (_tmp, reg) = setup_fresh();
    let work = reg.create("Work", "", None).unwrap();
    let other = reg.create("Other", "", None).unwrap();
    // The first look finds Work at Other's place, as if Work had moved and something
    // else had been made where it was; the next finds it where it is.
    let looks = std::cell::Cell::new(0);
    let db = open_found(|| {
        looks.set(looks.get() + 1);
        Ok(if looks.get() == 1 {
            Found { path: other.db_path.clone(), uuid: Some(work.uuid.clone()) }
        } else {
            Found::from(work.clone())
        })
    })
    .unwrap();
    assert_eq!(looks.get(), 2);
    assert_eq!(db.folder_uuid().unwrap(), work.uuid);

    // Never found where it is: refused, after a few looks.
    let looks = std::cell::Cell::new(0);
    let err = open_found(|| {
        looks.set(looks.get() + 1);
        Ok(Found { path: other.db_path.clone(), uuid: Some(work.uuid.to_lowercase()) })
    })
    .err()
    .unwrap();
    assert_eq!(looks.get(), OPEN_TRIES);
    assert!(err.contains(&work.short_id()) && err.contains("try again"), "{err}");

    // Gone from where it was found, and found where it went.
    let looks = std::cell::Cell::new(0);
    let db = open_found(|| {
        looks.set(looks.get() + 1);
        Ok(if looks.get() == 1 {
            Found { path: reg.home.join("gone").join(DB_FILE), uuid: Some(work.uuid.clone()) }
        } else {
            Found::from(work.clone())
        })
    })
    .unwrap();
    assert_eq!(db.folder_uuid().unwrap(), work.uuid);
    assert!(!reg.home.join("gone").exists(), "nothing made where it was looked for");

    // A file that is there and can't be opened says why at once.
    let looks = std::cell::Cell::new(0);
    let junk = reg.home.join("junk.db");
    std::fs::write(&junk, b"not a database at all, not even close to one").unwrap();
    assert!(open_found(|| {
        looks.set(looks.get() + 1);
        Ok(Found { path: junk.clone(), uuid: None })
    })
    .is_err());
    assert_eq!(looks.get(), 2, "looked for once more, found just there, and said");
}

/// A root memory.db that is a link whose file is gone is the first folder, unusable, as
/// in 5.3.0: refused with the reason and named by the scan, never taken for there being
/// no first folder.
#[cfg(unix)]
#[test]
fn a_root_link_whose_file_is_gone_is_the_first_folder_that_cant_be_opened() {
    let (tmp, reg) = setup_fresh();
    reg.create("Work", "", None).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("unplugged").join(DB_FILE), reg.home.join(DB_FILE)).unwrap();
    let err = reg.resolve(None, None, None).unwrap_err();
    assert!(err.starts_with("Failed to open database: unable to open database file"), "{err}");
    let scan = reg.scan();
    assert_eq!(scan.first_folder_problem.as_deref(), Some(err.as_str()));
    assert!(!scan.is_empty());
    assert_eq!(names(&reg), ["Work"]);
    assert!(std::fs::symlink_metadata(reg.home.join(DB_FILE)).unwrap().file_type().is_symlink(), "left as it is");
    assert!(!tmp.path().join("unplugged").exists(), "nothing made where it leads");
}

/// Something other than the folder found, at the place it was found (another folder, or a
/// file that is no folder), is not opened at all: opening brings a file's schema up to
/// date and sets its journal, and nothing may be written to a file nobody named.
#[test]
fn a_file_other_than_the_folder_found_is_not_opened_or_changed() {
    let (_tmp, reg) = setup_fresh();
    let work = reg.create("Work", "", None).unwrap();
    let other = reg.create("Other", "", None).unwrap();
    Connection::open(&other.db_path).unwrap().pragma_update(None, "journal_mode", "DELETE").unwrap();
    let empty = reg.home.join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    for path in [other.db_path.clone(), empty.clone()] {
        let err = open_found(|| Ok(Found { path: path.clone(), uuid: Some(work.uuid.clone()) })).err().unwrap();
        assert!(err.contains(&work.short_id()), "{err}");
    }
    assert_eq!(std::fs::metadata(&empty).unwrap().len(), 0, "nothing written to a file that is no folder");
    let mode: String = Connection::open(&other.db_path).unwrap().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, "delete", "another folder's file left as it was");
}

/// A first folder that can't be used, or none at all, is said without opening every
/// folder, as in 5.3.0: a window asks for its folder every few seconds.
#[cfg(unix)]
#[test]
fn a_first_folder_that_cant_be_used_is_said_without_a_scan() {
    let (tmp, reg) = setup_fresh();
    reg.create("Work", "", None).unwrap();
    let opened = || identity::OPENED.with(|n| n.get());
    let before = opened();
    assert_eq!(reg.resolve(None, None, None).unwrap_err(), NO_FOLDER_NAMED);
    assert_eq!(opened(), before, "no folder opened to say there is no first folder");
    std::os::unix::fs::symlink(tmp.path().join("unplugged").join(DB_FILE), reg.home.join(DB_FILE)).unwrap();
    let before = opened();
    assert!(reg.resolve(None, None, None).unwrap_err().contains("unable to open database file"));
    assert_eq!(opened(), before, "no folder opened to say the first can't be");
}

/// A data directory that can't be looked in may hold a first folder: that is said, as in
/// 5.3.0, never taken for there being none.
#[cfg(unix)]
#[test]
fn a_data_directory_that_cant_be_looked_in_is_not_taken_for_one_with_no_first_folder() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return; // Permissions don't hold for the superuser.
    }
    let (_tmp, reg) = setup();
    std::fs::set_permissions(&reg.home, std::fs::Permissions::from_mode(0o600)).unwrap();
    let err = reg.resolve(None, None, None).err();
    std::fs::set_permissions(&reg.home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let err = err.expect("refused");
    assert_ne!(err, NO_FOLDER_NAMED);
    assert!(err.contains("memory.db"), "{err}");
}

// ---------------------------------------------------------------------------------------
// `folder move-first`: the first folder moves only when a person asks, after a verified
// backup, and only while no other program has it open. A scan never starts it.
// ---------------------------------------------------------------------------------------

use super::first::{FirstMove, Running};

/// The move as the command makes it, with no other Geniuz program running.
fn move_first(reg: &Registry) -> FirstMove {
    reg.move_first_with(&|| Ok(Vec::new())).outcome
}

/// The folder's ID, from a move that happened; anything else fails the test.
fn moved(m: FirstMove) -> (String, PathBuf) {
    match m {
        FirstMove::Moved { uuid, backup, .. } => (uuid, backup),
        other => panic!("not moved: {other:?}"),
    }
}

fn refused(m: FirstMove) -> (String, Option<PathBuf>) {
    match m {
        FirstMove::Refused { why, backup } => (why, backup),
        other => panic!("not refused: {other:?}"),
    }
}

/// What may be at a root `memory.db-wal`, `-shm` or `-journal` after the first folder has
/// moved: on Mac and Linux the move's guard, an empty directory (see `guard_root`);
/// elsewhere nothing. Never a file: no log, shared memory or journal is left at the root.
fn assert_guard_or_nothing(path: &Path) {
    #[cfg(unix)]
    {
        let meta = std::fs::symlink_metadata(path).unwrap_or_else(|e| panic!("no guard at {}: {e}", path.display()));
        assert!(meta.is_dir(), "{} is not the move's guard: {:?}", path.display(), meta.file_type());
        assert_eq!(std::fs::read_dir(path).unwrap().count(), 0, "{} holds something", path.display());
    }
    #[cfg(not(unix))]
    assert!(std::fs::symlink_metadata(path).is_err(), "{} left at the root", path.display());
}

fn guard_paths(reg: &Registry) -> Vec<PathBuf> {
    super::first::GUARDS.iter().map(|g| reg.home.join(g)).collect()
}

/// Make a file or directory look `by` older. On Windows through a handle opened to
/// change attributes: a read-only handle is refused ("Access is denied"), and a
/// directory opens only with backup semantics. Mac and Linux take a read-only handle,
/// which is also the only way they open a directory.
fn age(path: &Path, by: std::time::Duration) {
    let then = std::time::SystemTime::now() - by;
    #[cfg(unix)]
    let handle = std::fs::File::open(path);
    #[cfg(windows)]
    let handle = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        std::fs::OpenOptions::new().access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)
    };
    handle.unwrap().set_modified(then).unwrap();
}

/// Out of WAL mode, as the move leaves a file before it makes its guards: SQLite removes
/// the `-wal` and `-shm`.
#[cfg(unix)]
fn out_of_wal(db: &Path) {
    let mode: String = Connection::open(db).unwrap().query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, "delete");
}

fn journal_mode(db: &Path) -> String {
    Connection::open(db).unwrap().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap()
}

/// A first folder at the root, with one memory, as a Geniuz before 5.3.1 leaves it.
fn root_with_a_memory() -> (TempDir, Registry, PathBuf, String) {
    let (tmp, reg) = setup_fresh();
    let db = reg.ensure_default().unwrap();
    add_memory(&db, M1);
    let uuid = read_identity(&db).unwrap().uuid;
    (tmp, reg, db, uuid)
}

/// Everything under a directory, by path: a file's bytes, a link's target, or a directory.
fn snapshot(dir: &Path) -> std::collections::BTreeMap<PathBuf, String> {
    let mut out = std::collections::BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            let meta = std::fs::symlink_metadata(&p).unwrap();
            let what = if meta.file_type().is_symlink() {
                format!("link to {}", std::fs::read_link(&p).unwrap().display())
            } else if meta.is_dir() {
                todo.push(p.clone());
                "directory".to_string()
            } else {
                let bytes = std::fs::read(&p).unwrap();
                format!("{} bytes, {:x}", bytes.len(), sha2::Digest::finalize(<sha2::Sha256 as sha2::Digest>::new_with_prefix(&bytes)))
            };
            out.insert(p.strip_prefix(dir).unwrap().to_path_buf(), what);
        }
    }
    out
}

/// With the old layout in place, a scan, a read that names no folder, a find and the
/// line `folder list` adds change nothing on disk, names or bytes: no move is started,
/// nothing is noted, guarded or linked. Measured on a live store, in WAL mode, with
/// memories still in its `-wal` and its `-shm` beside it, as a Geniuz before 5.3.1 leaves it.
#[test]
fn a_scan_with_the_old_layout_changes_nothing_on_disk() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    reg.create("Work", "", None).unwrap();
    {
        let db = open_found(|| reg.find(DEFAULT_NAME).map(Found::from)).unwrap();
        db.keep("kept the way 5.3.0 keeps", "kept", None).unwrap();
    }
    // A memory left in the -wal by a program that is still running.
    let held = Connection::open(&root).unwrap();
    held.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    held.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M2]).unwrap();
    assert!(std::fs::metadata(reg.home.join("memory.db-wal")).unwrap().len() > 0);
    // Once, for what every read leaves the first time (the -shm of a file read in WAL mode).
    reg.scan();
    let before = snapshot(&reg.home);
    for _ in 0..3 {
        let scan = reg.scan();
        assert_eq!(scan.folders.len(), 2);
        assert_eq!(reg.resolve(None, None, None).unwrap(), root);
        assert_eq!(reg.find(DEFAULT_NAME).unwrap().uuid, uuid);
        assert_eq!(reg.at_root(), Some(super::first::AtRoot::FirstFolder(root.clone())));
    }
    let after = snapshot(&reg.home);
    // The -shm is SQLite's shared memory for readers: each read may mark it. Its name
    // is compared, not its bytes.
    let strip = |m: &std::collections::BTreeMap<PathBuf, String>| {
        m.iter().map(|(p, w)| (p.clone(), if p.ends_with("memory.db-shm") { "shm".into() } else { w.clone() })).collect::<Vec<_>>()
    };
    assert_eq!(strip(&before), strip(&after));
    assert!(!reg.home.join(super::first::FIRST_FOLDER_FILE).exists() && !reg.home.join(&uuid).exists());
    for g in guard_paths(&reg) {
        assert!(std::fs::symlink_metadata(&g).map_or(true, |m| m.is_file()), "{}", g.display());
    }
    drop(held);
}

/// The command moves "My memory" into a directory named by its ID, with its identity and
/// every memory, after a backup it names. The backup is whole (SQLite's integrity check,
/// the folder's ID, every memory), under the data directory's `backups`, as private as
/// the folder, and no scan takes it for a folder.
#[test]
fn move_first_backs_up_then_moves_my_memory_with_its_identity_and_memories() {
    let (_tmp, reg, db, uuid) = root_with_a_memory();
    add_memory(&db, M2);
    let ids = memory_ids(&db);
    let FirstMove::Moved { uuid: got, name, from, to, backup, memories, linked, made_again, name_clash } = move_first(&reg) else { panic!("not moved") };
    assert!(!made_again && !name_clash, "it is the first folder itself");
    assert_eq!(got, uuid.to_uppercase());
    assert_eq!(name, DEFAULT_NAME);
    assert_eq!(from, db);
    assert_eq!(to, reg.home.join(&uuid).join(DB_FILE));
    assert_eq!(memories, 2);
    assert_eq!(linked, cfg!(unix));
    let scan = reg.scan();
    let [one] = scan.folders.as_slice() else { panic!("{:?}", scan.folders) };
    assert_eq!(one.uuid, uuid, "the same ID, so every address into it still opens");
    assert_eq!(one.db_path, to);
    assert!(scan.blocked.is_empty(), "the backup is no copy a scan finds: {:?}", scan.blocked);
    assert_eq!(memory_ids(&to), ids);
    assert_eq!(journal_mode(&to), "wal", "in WAL mode again under its new name");
    #[cfg(unix)]
    {
        assert!(std::fs::symlink_metadata(&db).unwrap().file_type().is_symlink());
        assert_eq!(canonical(&db), canonical(&to));
    }
    #[cfg(not(unix))]
    assert!(!db.exists(), "nothing left at the root");
    for end in ["-wal", "-shm", "-journal"] {
        assert_guard_or_nothing(&reg.home.join(format!("{DB_FILE}{end}")));
    }
    assert_eq!(reg.first_noted().as_deref(), Some(uuid.as_str()));
    assert_eq!(reg.resolve(None, None, None).unwrap(), to, "still the folder read when none is named");
    assert_eq!(reg.at_root(), None);

    // The backup.
    assert_eq!(backup.parent(), Some(reg.home.join(super::first::BACKUP_DIR).as_path()));
    let file = backup.file_name().unwrap().to_string_lossy().into_owned();
    assert!(file.starts_with(&format!("first-folder-{}-", &uuid[..8])) && file.ends_with(".db"), "{file}");
    let b = Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(b.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
    assert_eq!(get_meta(&b, KEY_UUID).unwrap(), uuid);
    drop(b);
    assert_eq!(memory_ids(&backup), ids);
    let entries: Vec<_> = std::fs::read_dir(backup.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(entries.len(), 1, "the backup alone, no journal or partial file: {entries:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&backup), mode(&to), "as private as the folder");
    }
    // Never removed: a later scan, and a second run, leave it.
    reg.scan();
    assert!(matches!(move_first(&reg), FirstMove::Already { .. }));
    assert_eq!(memory_ids(&backup), ids);
}

/// A backup that can't be made moves nothing: the file is still at the root, in WAL
/// mode again, read there, and nothing of the move (note, guards, directory, link) is made.
#[test]
fn a_backup_that_fails_moves_nothing() {
    // Where the backups go is taken by a file, so the directory can't be made.
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    std::fs::write(reg.home.join(super::first::BACKUP_DIR), "someone's").unwrap();
    let before = snapshot(&reg.home);
    let (why, backup) = refused(move_first(&reg));
    assert!(why.contains("backup couldn't be made") && why.contains("Nothing was moved"), "{why}");
    assert_eq!(backup, None);
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file());
    assert_eq!(journal_mode(&root), "wal");
    assert_eq!(memory_ids(&root), [M1.to_lowercase()]);
    assert!(!reg.home.join(&uuid).exists() && reg.first_noted().is_none());
    for g in guard_paths(&reg) {
        assert!(std::fs::symlink_metadata(&g).map_or(true, |m| m.is_file()), "{}", g.display());
    }
    assert_eq!(std::fs::read_to_string(reg.home.join(super::first::BACKUP_DIR)).unwrap(), "someone's");
    let after = snapshot(&reg.home);
    let names = |m: &std::collections::BTreeMap<PathBuf, String>| {
        m.keys().filter(|p| !["memory.db-wal", "memory.db-shm", "registry.lock"].contains(&p.to_string_lossy().as_ref())).cloned().collect::<Vec<_>>()
    };
    assert_eq!(names(&before), names(&after));
    assert_eq!(reg.resolve(None, None, None).unwrap(), root);

    // A backups directory nothing can be written in: the same, and nothing is left in it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, reg, root, uuid) = root_with_a_memory();
        if unsafe { libc::geteuid() } == 0 {
            return; // Permissions don't stop root.
        }
        let dir = reg.home.join(super::first::BACKUP_DIR);
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let (why, _) = refused(move_first(&reg));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(why.contains("backup couldn't be made"), "{why}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        assert!(std::fs::symlink_metadata(&root).unwrap().is_file() && !reg.home.join(&uuid).exists());
        // And once it can be written, the move is made.
        moved(move_first(&reg));
    }
}

/// Run again, the command says the folder has moved already and changes nothing; on a
/// data directory with no first folder it says there is nothing to move, and changes
/// nothing either.
#[test]
fn a_second_run_and_a_run_with_no_first_folder_change_nothing() {
    let (_tmp, reg, _root, uuid) = root_with_a_memory();
    moved(move_first(&reg));
    let before = snapshot(&reg.home);
    for _ in 0..2 {
        match move_first(&reg) {
            FirstMove::Already { uuid: got, at } => {
                assert_eq!(got, uuid);
                assert_eq!(at, reg.home.join(&uuid).join(DB_FILE));
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(snapshot(&reg.home), before);

    let (_tmp, reg) = setup_fresh();
    reg.create("Work", "", None).unwrap();
    let before = snapshot(&reg.home);
    assert_eq!(move_first(&reg), FirstMove::Nothing);
    assert_eq!(snapshot(&reg.home), before);
}

/// The first folder moves only while no other program has it open: one that had it open
/// would go on using the names it opened it by. In use, the command refuses, makes no
/// backup, and the file is still read where it is; a memory still in its `-wal` moves
/// with it once the other program has let go.
#[test]
fn move_first_refuses_while_the_file_is_open_in_another_program() {
    let (_tmp, reg) = setup_fresh();
    let db = reg.ensure_default().unwrap();
    // A connection held open while the memory is kept, so it stays in the -wal.
    let held = Connection::open(&db).unwrap();
    held.pragma_update(None, "journal_mode", "WAL").unwrap();
    held.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    add_memory(&db, M1);
    let uuid = read_identity(&db).unwrap().uuid;
    let (why, backup) = refused(move_first(&reg));
    assert!(why.contains("open in another program") && why.contains("Nothing was moved"), "{why}");
    assert_eq!(backup, None);
    assert!(!reg.home.join(super::first::BACKUP_DIR).exists(), "no backup made");
    assert!(std::fs::symlink_metadata(&db).unwrap().is_file(), "still at the root");
    assert_eq!(memory_ids(&db), [M1.to_lowercase()]);
    assert_eq!(reg.resolve(None, None, None).unwrap(), db, "and still read there");
    assert!(!reg.home.join(&uuid).exists(), "no directory made for a move that didn't happen");
    assert!(reg.first_noted().is_none());

    drop(held);
    let (got, backup) = moved(move_first(&reg));
    assert_eq!(got, uuid);
    let to = reg.home.join(&uuid).join(DB_FILE);
    assert_eq!(memory_ids(&to), [M1.to_lowercase()]);
    assert_eq!(memory_ids(&backup), [M1.to_lowercase()], "the memory from the -wal is in the backup too");
}

/// A Geniuz before 5.3.1 that is still running after the move, or is run again, finds
/// its first folder through the link left at the root: it makes no new one, reads and
/// keeps in the same file, and its `-wal` is beside the file, not beside the link.
#[cfg(unix)]
#[test]
fn an_older_geniuz_finds_its_first_folder_through_the_link_left_at_the_root() {
    let (_tmp, reg, root, id) = root_with_a_memory();
    moved(move_first(&reg));
    let first = reg.resolve(None, None, None).unwrap();
    assert_eq!(first, reg.home.join(&id).join(DB_FILE));
    assert_eq!(std::fs::read_link(&root).unwrap(), Path::new(&id).join(DB_FILE), "a link beside itself, not a full path");

    // What every start of a Geniuz before 5.3.1 does: make the root file if there is none.
    assert_eq!(reg.ensure_default().unwrap(), root);
    assert!(std::fs::symlink_metadata(&root).unwrap().file_type().is_symlink(), "nothing was made in the link's place");
    assert_eq!(read_identity(&root).unwrap().uuid, id);
    let older = Connection::open(&root).unwrap();
    older.pragma_update(None, "journal_mode", "WAL").unwrap();
    older.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    older.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M2]).unwrap();
    assert!(reg.home.join(&id).join(format!("{DB_FILE}-wal")).is_file(), "the -wal is beside the file");
    assert_guard_or_nothing(&reg.home.join(format!("{DB_FILE}-wal")));
    let mut ids = memory_ids(&first);
    ids.sort();
    assert_eq!(ids, [M1.to_lowercase(), M2.to_lowercase()]);
    drop(older);
    let scan = reg.scan();
    assert!(scan.blocked.is_empty(), "{:?}", scan.blocked);
    let mine: Vec<_> = scan.folders.iter().filter(|f| f.uuid == id).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].db_path, first, "the folder's own path, not the link's");
}

/// The link is taken away by a scan once the folder it leads to has gone elsewhere, so
/// an older Geniuz isn't left with a first folder it can't open, and comes back when the
/// folder does.
#[cfg(unix)]
#[test]
fn the_link_at_the_root_goes_when_the_first_folder_is_archived() {
    let (_tmp, reg, root, id) = root_with_a_memory();
    moved(move_first(&reg));
    assert!(std::fs::symlink_metadata(&root).unwrap().file_type().is_symlink());
    reg.archive(DEFAULT_NAME).unwrap();
    reg.scan();
    assert!(std::fs::symlink_metadata(&root).is_err(), "the link is gone");
    reg.restore(&id).unwrap();
    reg.scan();
    assert_eq!(canonical(&root), canonical(&reg.home.join(&id).join(DB_FILE)));
}

/// With no link at the root (Windows, or a link that was lost), an older Geniuz finds no
/// memory.db there and makes a new, empty one with an ID of its own. A scan leaves it as
/// it is; `folder list` names it. While it is there "My memory" names two folders, and
/// a keep or a read that names it is refused. The command moves it, empty or not, and
/// names it for what it is, so that "My memory" names one folder again. An older Geniuz
/// that starts again makes another, and the command moves that one too. The first stays
/// the first throughout.
#[test]
fn a_root_file_an_older_geniuz_makes_again_is_moved_only_by_the_command_and_named_for_what_it_is() {
    let (_tmp, reg, root, first_id) = root_with_a_memory();
    moved(move_first(&reg));
    let first = reg.resolve(None, None, None).unwrap();
    // No link there, as on Windows, nor the move's guards.
    let _ = std::fs::remove_file(&root);
    reg.take_guards_down();
    // What a Geniuz before 5.3.1 does on its next start.
    let again = reg.ensure_default().unwrap();
    let again_id = read_identity(&again).unwrap().uuid;
    assert_ne!(again_id, first_id, "an empty store gets a random ID");
    assert_eq!(reg.at_root(), Some(super::first::AtRoot::MadeAgain(root.clone())));
    let before = snapshot(&reg.home);
    reg.scan();
    assert_eq!(snapshot(&reg.home).keys().collect::<Vec<_>>(), before.keys().collect::<Vec<_>>(), "a scan moves nothing");
    assert_eq!(reg.resolve(None, None, None).unwrap(), first, "the first is still the one read when none is named");
    assert!(reg.find(DEFAULT_NAME).unwrap_err().contains("More than one folder"), "two folders have the name");

    // Empty as it is, the command moves it.
    let (got, backup) = moved(move_first(&reg));
    assert_eq!(got, again_id);
    assert!(memory_ids(&backup).is_empty(), "it held nothing, and so does its backup");
    assert_eq!(reg.find(DEFAULT_NAME).unwrap().db_path, first, "\"My memory\" means one folder again");
    let empty_one = reg.scan().folders.into_iter().find(|f| f.uuid == again_id).unwrap();
    assert_eq!(empty_one.db_path, reg.home.join(&again_id).join(DB_FILE));
    assert!(empty_one.name.starts_with("My memory (from an older Geniuz, "), "{}", empty_one.name);

    // The older Geniuz starts again and makes another, which this time is kept in.
    let _ = std::fs::remove_file(&root);
    reg.take_guards_down();
    let again = reg.ensure_default().unwrap();
    let again_id = read_identity(&again).unwrap().uuid;
    assert_ne!(again_id, got, "another, with an ID of its own");
    add_memory(&root, M1);
    let (got, backup) = moved(move_first(&reg));
    assert_eq!(got, again_id);
    assert_eq!(memory_ids(&backup), [M1.to_lowercase()]);
    assert_eq!(reg.first_noted().unwrap(), first_id, "the note still names the first");
    assert_eq!(reg.resolve(None, None, None).unwrap(), first);
    let short: String = again_id.chars().take(8).collect();
    let scan = reg.scan();
    let again = scan.folders.iter().find(|f| f.uuid == again_id).unwrap();
    assert_eq!(again.db_path, reg.home.join(&again_id).join(DB_FILE));
    assert_eq!(again.name, format!("My memory (from an older Geniuz, {short})"));
    assert_eq!(reg.find(DEFAULT_NAME).unwrap().db_path, first, "\"My memory\" means one folder");
    // Where the system has links, the link for older versions leads to the first again.
    #[cfg(unix)]
    {
        reg.scan();
        assert_eq!(canonical(&root), canonical(&first));
    }
}

/// A move that is refused changes nothing, the folder's name included. The name a
/// folder made again is given was once written before the file was held, so a move
/// refused because another program had the file open left it renamed, with "Nothing
/// was moved" beside it.
#[cfg(unix)]
#[test]
fn a_refused_move_of_a_folder_made_again_leaves_its_name_as_it_was() {
    let (_tmp, reg, root, _first_id) = root_with_a_memory();
    moved(move_first(&reg));
    let _ = std::fs::remove_file(&root);
    reg.take_guards_down();
    let again = reg.ensure_default().unwrap();
    assert_eq!(read_identity(&again).unwrap().name, DEFAULT_NAME);

    let held = Connection::open(&root).unwrap();
    held.execute_batch("BEGIN; SELECT COUNT(*) FROM memories;").unwrap();
    let (why, _) = refused(move_first(&reg));
    assert!(why.contains("is open in another program"), "{why}");
    drop(held);
    assert_eq!(read_identity(&root).unwrap().name, DEFAULT_NAME, "refused, and renamed all the same");
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file(), "it is where it was");

    // Let go, it moves, and has its name once it has moved.
    let (got, _) = moved(move_first(&reg));
    let now = reg.scan().folders.into_iter().find(|f| f.uuid == got).unwrap();
    assert!(now.name.starts_with("My memory (from an older Geniuz, "), "{}", now.name);
}

/// The move Geniuz makes by itself, on a drive with room, of a folder of any size.
#[cfg(unix)]
fn by_itself(reg: &Registry, others: &dyn Fn() -> Result<(), String>) -> Option<FirstMove> {
    reg.move_first_by_itself_if(u64::MAX, &|_| Some(u64::MAX), others)
}

/// The window and the MCP server move the first folder as they start, into a directory
/// named by the ID it has, with its backup and the link. Once: after that there is
/// nothing to try. While an older Geniuz may be running it isn't tried, and nothing on
/// disk changes.
#[cfg(unix)]
#[test]
fn geniuz_moves_the_first_folder_by_itself_once_no_older_one_runs() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    let before = snapshot(&reg.home);
    let waits = by_itself(&reg, &|| Err("an older one runs.".into()));
    assert!(matches!(waits, Some(FirstMove::Refused { why, backup: None }) if why == "an older one runs."));
    assert_eq!(snapshot(&reg.home), before, "not now: nothing is touched");

    let Some(FirstMove::Moved { uuid: got, to, linked, .. }) = by_itself(&reg, &|| Ok(())) else { panic!("not moved") };
    assert_eq!((got.as_str(), &to), (uuid.as_str(), &reg.home.join(&uuid).join(DB_FILE)), "under the ID it had");
    assert!(linked && canonical(&root) == canonical(&to));
    assert_eq!(memory_ids(&to), [M1.to_lowercase()]);
    assert_eq!(reg.resolve(None, None, None).unwrap(), to);
    assert_eq!(by_itself(&reg, &|| panic!("nothing to move, so nothing to look for")), None);

    // A data directory with no first folder: nothing made, nothing looked for.
    let (_tmp, reg) = setup_fresh();
    assert_eq!(by_itself(&reg, &|| panic!("no first folder")), None);
}

/// What keeps refusing the move doesn't fill the disk with backups: a guard's name that
/// is taken is seen before one is made, and after three backups it isn't tried again.
/// The command still says why.
#[cfg(unix)]
#[test]
fn a_move_that_is_always_refused_stops_being_tried() {
    let (_tmp, reg, root, _uuid) = root_with_a_memory();
    let taken = reg.home.join("memory.db-journal");
    std::fs::create_dir(&taken).unwrap();
    std::fs::write(taken.join("someone's"), "x").unwrap();
    assert!(matches!(by_itself(&reg, &|| Ok(())), Some(FirstMove::Refused { backup: None, .. })));
    assert!(!reg.home.join(super::first::BACKUP_DIR).exists());
    std::fs::remove_dir_all(&taken).unwrap();
    let backups = reg.home.join(super::first::BACKUP_DIR);
    std::fs::create_dir(&backups).unwrap();
    for n in 1..=3 {
        std::fs::write(backups.join(format!("first-folder-AAAA000{n}-20261216-220000.db")), "x").unwrap();
    }
    assert!(matches!(by_itself(&reg, &|| Ok(())), Some(FirstMove::Refused { backup: None, .. })));
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file());
    moved(move_first(&reg));
}

/// A backup that was stopped or failed leaves none to count, so each is counted as it is
/// started: after three it isn't tried again by itself. A move that is made ends the count.
#[cfg(unix)]
#[test]
fn a_backup_that_never_ends_is_tried_three_times() {
    use super::first::TRIES_FILE;
    let (_tmp, reg, root, _uuid) = root_with_a_memory();
    // No backup can be made: its directory's name is a file's.
    let backups = reg.home.join(super::first::BACKUP_DIR);
    std::fs::write(&backups, "x").unwrap();
    for n in 1..=3 {
        assert!(matches!(by_itself(&reg, &|| Ok(())), Some(FirstMove::Refused { .. })));
        assert_eq!(std::fs::read_to_string(reg.home.join(TRIES_FILE)).unwrap().trim(), n.to_string());
    }
    let Some(FirstMove::Refused { why, .. }) = by_itself(&reg, &|| panic!("not tried again")) else { panic!() };
    assert!(why.contains("tried 3 times") && why.contains("move-first"), "{why}");
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file());
    std::fs::remove_file(&backups).unwrap();
    moved(move_first(&reg));
    assert!(!reg.home.join(TRIES_FILE).exists());
}

/// The check says what a move by itself would do, with the same holds as the move, and
/// changes nothing.
#[cfg(unix)]
#[test]
fn the_first_move_check_says_what_would_happen_and_changes_nothing() {
    use super::first::{FirstWait, InTheWay, ROOM_LEFT};
    let (_tmp, reg, root, _uuid) = root_with_a_memory();
    let before = snapshot(&reg.home);
    let none = || Ok(Vec::new());
    assert_eq!(reg.first_move_check_if(u64::MAX, &|_| Some(u64::MAX), &none), FirstWait::Ready);
    let claude = InTheWay { pid: 4242, program: "geniuz mcp serve".into(), why: "older" };
    let one = || Ok(vec![InTheWay { pid: 4242, program: "geniuz mcp serve".into(), why: "older" }]);
    assert_eq!(reg.first_move_check_if(u64::MAX, &|_| Some(u64::MAX), &one), FirstWait::Programs(vec![claude]));
    let size = std::fs::metadata(&root).unwrap().len();
    let FirstWait::Stays(why) = reg.first_move_check_if(size - 1, &|_| Some(u64::MAX), &none) else { panic!() };
    assert!(why.contains("takes a while"), "{why}");
    let FirstWait::Stays(why) = reg.first_move_check_if(u64::MAX, &|_| Some(size + ROOM_LEFT - 1), &|| panic!("not asked once held back")) else { panic!() };
    assert!(why.contains("isn't room"), "{why}");
    let FirstWait::Stays(why) = reg.first_move_check_if(u64::MAX, &|_| Some(u64::MAX), &|| Err("can't list them".into())) else { panic!() };
    assert_eq!(why, "can't list them");
    assert_eq!(snapshot(&reg.home), before, "a check changes nothing");
    // Moved, there is nothing left to check.
    moved(move_first(&reg));
    assert_eq!(reg.first_move_check_if(u64::MAX, &|_| Some(u64::MAX), &none), FirstWait::Nothing);
}

/// Guards up with My memory still at the root, while the folders' lock is held, are
/// another Geniuz's move under way: said so, and nothing touched.
#[cfg(unix)]
#[test]
fn a_move_under_way_elsewhere_is_named_as_one() {
    let (_tmp, reg, root, _uuid) = root_with_a_memory();
    for guard in super::first::GUARDS {
        let _ = std::fs::remove_file(reg.home.join(guard));
        std::fs::create_dir(reg.home.join(guard)).unwrap();
    }
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(reg.home.join(LOCK_FILE)).unwrap();
    lock.lock().unwrap();
    let before = snapshot(&reg.home);
    let Some(FirstMove::Refused { why, backup: None }) = by_itself(&reg, &|| Ok(())) else { panic!() };
    assert_eq!(why, "another Geniuz is moving it at this moment.");
    assert_eq!(snapshot(&reg.home), before, "nothing touched while it moves");
    // Once that lock is let go, the next start settles the guards and moves it.
    lock.unlock().unwrap();
    assert!(matches!(by_itself(&reg, &|| Ok(())), Some(FirstMove::Moved { .. })));
    assert!(std::fs::symlink_metadata(&root).unwrap().file_type().is_symlink());
}

/// A move that was stopped once its guards were up is finished by the next start, as it is
/// by any scan: the guards are its own, not something else's.
#[cfg(unix)]
#[test]
fn a_start_clears_the_guards_a_stopped_move_left_and_moves_the_folder() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    std::fs::write(reg.home.join(super::first::FIRST_FOLDER_FILE), format!("{uuid}\n")).unwrap();
    for guard in super::first::GUARDS {
        let _ = std::fs::remove_file(reg.home.join(guard));
        std::fs::create_dir(reg.home.join(guard)).unwrap();
    }
    // Not moved now, the folder can be used again all the same.
    assert!(matches!(by_itself(&reg, &|| Err("not now".into())), Some(FirstMove::Refused { .. })));
    assert!(super::first::GUARDS.iter().all(|g| !reg.home.join(g).is_dir()));
    assert_eq!(memory_ids(&root), [M1.to_lowercase()]);
    for guard in super::first::GUARDS {
        let _ = std::fs::remove_file(reg.home.join(guard));
        std::fs::create_dir(reg.home.join(guard)).unwrap();
    }
    assert!(matches!(by_itself(&reg, &|| Ok(())), Some(FirstMove::Moved { .. })));
}

/// The free space is read, and it is bytes: no more than the drive could hold.
#[cfg(unix)]
#[test]
fn the_free_space_on_a_drive_is_read() {
    let tmp = tempfile::tempdir().unwrap();
    let free = super::first::free_space(tmp.path()).unwrap();
    println!("free: {free}");
    assert!(free > 0 && free < 1 << 60, "{free}");
    assert_eq!(super::first::free_space(&tmp.path().join("gone")), None);
}

/// Nothing is started that would fill the drive or keep an MCP client waiting, and
/// nothing is tried, or said, where nothing can be written.
#[cfg(unix)]
#[test]
fn a_first_folder_too_large_for_the_drive_or_the_server_is_left_for_now() {
    use super::first::ROOM_LEFT;
    use std::os::unix::fs::PermissionsExt;
    let (_tmp, reg, root, _uuid) = root_with_a_memory();
    let before = snapshot(&reg.home);
    let size = std::fs::metadata(&root).unwrap().len();
    let why = |m: Option<FirstMove>| match m {
        Some(FirstMove::Refused { why, backup: None }) => why,
        other => panic!("{other:?}"),
    };
    let short = why(reg.move_first_by_itself_if(u64::MAX, &|_| Some(size + ROOM_LEFT - 1), &|| Ok(())));
    assert!(short.contains("isn't room on the drive") && short.contains(&format!("; {} MB are", (size + ROOM_LEFT - 1) / 1_000_000)), "{short}");
    assert!(!short.contains("nearly full"), "a large folder on a roomy drive isn't a full drive: {short}");
    let large = why(reg.move_first_by_itself_if(size - 1, &|_| Some(u64::MAX), &|| Ok(())));
    assert!(large.contains("takes a while"), "{large}");
    std::fs::set_permissions(&reg.home, std::fs::Permissions::from_mode(0o500)).unwrap();
    // The system's own account can write anywhere.
    if std::fs::write(reg.home.join("probe"), "").is_err() {
        assert_eq!(by_itself(&reg, &|| Ok(())), None);
    }
    std::fs::set_permissions(&reg.home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let _ = std::fs::remove_file(reg.home.join("probe"));
    assert_eq!(snapshot(&reg.home), before, "nothing is touched");
    assert!(matches!(
        reg.move_first_by_itself_if(size, &|_| Some(size + ROOM_LEFT), &|| Ok(())),
        Some(FirstMove::Moved { .. })
    ));
}

/// A change that holds the folders' lock doesn't wait for itself when the folder it names
/// isn't there.
#[test]
fn a_change_to_a_folder_that_is_not_here_says_so_at_once() {
    let (_tmp, reg) = setup();
    let began = std::time::Instant::now();
    assert!(reg.set_pinned("Nope", true).unwrap_err().starts_with("No folder called"));
    assert!(reg.rename("Nope", "X").unwrap_err().starts_with("No folder called"));
    assert!(reg.set_face("Nope", "").unwrap_err().starts_with("No folder called"));
    assert!(reg.archive("Nope").unwrap_err().starts_with("No folder called"));
    assert!(reg.relocate("Nope", &reg.home.join("elsewhere")).unwrap_err().starts_with("No folder called"));
    assert!(began.elapsed() < std::time::Duration::from_secs(5), "{:?}", began.elapsed());
}

/// One program in the way is enough, and it is named. One whose start can't be told is in
/// the way; one that has ended, or is another person's, is not.
#[cfg(unix)]
#[test]
fn any_program_that_may_be_an_older_one_is_waited_for() {
    use super::first::{all_current, Started};
    let now = std::time::SystemTime::now();
    let list = |pids: &[u32]| pids.iter().map(|p| Running { pid: *p, program: format!("geniuz-{p}") }).collect::<Vec<_>>();
    let started = |pid: u32| match pid {
        1 | 2 => Started::At(now),
        3 => Started::Gone,
        4 => Started::AnotherPersons,
        _ => Started::Unknown,
    };
    let current = |r: &Running, when: std::time::SystemTime| r.pid == 1 && when == now;
    assert_eq!(all_current(&list(&[]), &started, &current), Ok(()));
    assert_eq!(all_current(&list(&[1, 3, 4]), &started, &current), Ok(()));
    for pid in [2, 5] {
        let why = all_current(&list(&[1, pid, 3]), &started, &current).unwrap_err();
        assert!(why.contains(&format!("geniuz-{pid}, process {pid}")), "{why}");
    }
}

/// A file another program holds is said to be in use, not to be no folder of Geniuz's.
#[test]
fn a_file_held_by_another_program_is_said_to_be_in_use() {
    let (_tmp, reg) = setup();
    let db = reg.create("Work", "", None).unwrap().db_path;
    let held = super::first::hold_alone(&db, || {}).unwrap();
    let other = Connection::open(&db).unwrap();
    other.busy_timeout(std::time::Duration::ZERO).unwrap();
    assert!(super::identity::memory_table(&other).unwrap_err().contains("using it just now"));
    drop(held);
    assert!(super::identity::memory_table(&other).is_ok());
}

/// A folder looked for in the instant another program is moving it is waited for, not
/// said to be missing.
#[test]
fn a_folder_being_moved_is_waited_for_before_it_is_said_to_be_missing() {
    let (_tmp, reg) = setup();
    let work = reg.create("Work", "", None).unwrap();
    let dir = work.db_path.parent().unwrap().to_path_buf();
    let aside = reg.home.join(".aside");
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(reg.home.join(LOCK_FILE)).unwrap();
    lock.lock().unwrap();
    std::fs::rename(&dir, &aside).unwrap();
    let mover = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        std::fs::rename(&aside, &dir).unwrap();
        drop(lock);
    });
    assert_eq!(reg.find("Work").unwrap().uuid, work.uuid);
    mover.join().unwrap();
    assert!(reg.find("Nowhere").unwrap_err().starts_with("No folder called"));

    // Still being changed after the wait: that is what is said, not that it isn't here.
    let lock = std::fs::File::open(reg.home.join(LOCK_FILE)).unwrap();
    lock.lock().unwrap();
    let why = reg.find("Nowhere").unwrap_err();
    assert!(why.contains("being changed just now") && why.contains("Nowhere"), "{why}");
    assert_eq!(reg.find("Work").unwrap().uuid, work.uuid, "one that is here is found at once");
}

/// In use at that moment, the folder stays where it is, and a later start moves it.
#[cfg(unix)]
#[test]
fn a_first_folder_in_use_waits_for_a_later_start() {
    let (_tmp, reg, root, _uuid) = root_with_a_memory();
    let open = Connection::open(&root).unwrap();
    open.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap();
    assert!(matches!(by_itself(&reg, &|| Ok(())), Some(FirstMove::Refused { backup: None, .. })));
    drop(open);
    assert!(matches!(by_itself(&reg, &|| Ok(())), Some(FirstMove::Moved { .. })));
}

/// The servers AI apps run, and which of them are from before the last update: only
/// `mcp serve`, only this installation's, only this person's.
#[cfg(unix)]
#[test]
fn servers_from_before_the_update_are_counted() {
    use super::first::{count_servers, AppFound, AppServers, Running, Servers, Started};
    use std::time::{Duration, SystemTime};
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("Geniuz.app/Contents");
    std::fs::create_dir_all(app.join("Resources")).unwrap();
    std::fs::create_dir_all(app.join("MacOS")).unwrap();
    let (cli, window, elsewhere) = (app.join("Resources/geniuz"), app.join("MacOS/geniuz-dashboard"), tmp.path().join("geniuz"));
    for f in [&cli, &window, &elsewhere] {
        std::fs::write(f, "program").unwrap();
    }
    let (after, before) = (SystemTime::now() + Duration::from_secs(60), SystemTime::now() - Duration::from_secs(60));
    // As a link on the PATH names it, and as the app aside it was moved to does.
    let link = tmp.path().join("bin-geniuz");
    std::os::unix::fs::symlink(&cli, &link).unwrap();
    let by = |pid: u32, path: &std::path::Path| Running { pid, program: format!("{} mcp serve", path.display()) };
    let serve = |pid| by(pid, &link);
    let started = |pid: u32| match pid {
        1 | 6 | 9 => Started::At(after),
        2 | 3 | 4 | 7 => Started::At(before),
        5 => Started::AnotherPersons,
        10 => Started::Unknown,
        _ => Started::Gone,
    };
    let file_of = |pid: u32| match pid {
        2 | 9 => Some(elsewhere.clone()),
        3 => None,
        _ => Some(cli.clone()),
    };
    let own = canonical(&window);
    let count = |programs: &[Running]| {
        let found = count_servers(&own, None, programs, &started, &file_of, &|_| None);
        assert_eq!(found.apps.iter().map(|a| a.open).sum::<usize>(), found.running + found.unsure);
        assert_eq!(found.apps.iter().map(|a| a.older).sum::<usize>(), found.older);
        assert!(found.apps.iter().all(|a| a.name.is_none()));
        Servers { apps: Vec::new(), ..found }
    };
    let bare = |pid| Running { pid, program: "geniuz mcp serve".into() };
    assert_eq!(count(&[]), Servers::default());
    assert_eq!(count(&[serve(1), serve(6)]), Servers { running: 2, ..Servers::default() });
    assert_eq!(count(&[serve(1), serve(2)]), Servers { running: 2, older: 1, ..Servers::default() }, "its old file was moved aside");
    assert_eq!(count(&[serve(3)]), Servers { running: 1, older: 1, ..Servers::default() }, "its old file is gone");
    assert_eq!(count(&[bare(1)]), Servers { running: 1, ..Servers::default() }, "named without a path, its file in place");
    assert_eq!(count(&[bare(7)]), Servers { running: 1, older: 1, ..Servers::default() });
    assert_eq!(count(&[bare(2), bare(3), serve(1)]), Servers { running: 1, unsure: 2, ..Servers::default() }, "its old file moved aside, or gone");
    assert_eq!(count(&[bare(9)]), Servers::default(), "another installation's, started since");
    assert_eq!(count(&[by(4, &elsewhere)]), Servers::default(), "another installation");
    let gone = tmp.path().join("Downloads/Geniuz.app/Contents/Resources/geniuz");
    assert_eq!(count(&[by(4, &gone)]), Servers { unsure: 1, ..Servers::default() }, "started from a path that is no longer there");
    assert_eq!(count(&[by(1, &gone)]), Servers::default(), "the same, started since");
    assert_eq!(count(&[serve(10), by(10, &elsewhere)]), Servers { unsure: 1, ..Servers::default() }, "no telling when it started");
    assert_eq!(count(&[serve(5), serve(8)]), Servers::default(), "another person's, and one gone meanwhile");
    assert_eq!(count(&[Running { pid: 7, program: "geniuz watch".into() }]), Servers::default(), "not a server");
    // install.sh's command line, beside a window that is a package of its own (Linux).
    let bin = tmp.path().join("home/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("geniuz.bin"), "program").unwrap();
    let bin = canonical(&bin);
    let there = [by(1, &bin.join("geniuz.bin")), by(2, &bin.join("geniuz.bin"))];
    assert_eq!(count(&there), Servers::default());
    // Which program runs each: 1, 2 and 3 are connections of one, 4 and 9 others of its kind.
    let code = |place: &str| Some(AppFound { name: "Claude Code", other: None, place: Some(place.into()) });
    let named = |pid: u32| match pid {
        1..=3 => Some((90, code("garden"))),
        4 => Some((91, code("shed"))),
        9 => Some((93, code("attic"))),
        6 | 7 => Some((92, None)), // two connections of one that can't be named
        _ => None,
    };
    let app = |name: Option<&str>, open, older, unsure, older_in: &[&str]| AppServers {
        name: name.map(String::from), open, older, unsure, older_in: older_in.iter().map(|s| s.to_string()).collect(),
    };
    let found = count_servers(&own, Some(&bin), &there, &started, &file_of, &named);
    assert_eq!(found, Servers { running: 2, older: 1, unsure: 0, apps: vec![app(Some("Claude Code"), 1, 1, 0, &["garden"])] });
    let all = [serve(1), serve(2), serve(3), serve(4), serve(9), serve(6), bare(7), serve(10), bare(2)];
    let found = count_servers(&own, None, &all, &started, &file_of, &named);
    assert_eq!((found.running, found.older, found.unsure), (7, 4, 2));
    assert_eq!(found.apps, [app(Some("Claude Code"), 3, 2, 0, &["garden", "shed"]), app(None, 2, 1, 1, &[])],
        "a program counts once, as older where one of its connections is");
}

/// The app a server belongs to, as a person knows it.
#[cfg(unix)]
#[test]
fn the_app_that_runs_a_server_is_named_as_a_person_knows_it() {
    use super::first::{app_of, parent_of, working_dir, AppFound};
    // Each program: itself, its parent, and its own name.
    let all: &[(u32, u32, &str)] = &[
        (10, 1, "/Applications/Claude.app/Contents/MacOS/Claude"), (11, 10, "/Applications/Claude.app/Contents/Helpers/disclaimer"), (12, 11, "geniuz"),
        (20, 90, "claude"), (21, 20, "geniuz"), (22, 20, "/bin/sh"), (23, 22, "geniuz.bin"),
        (30, 90, "/Applications/Cursor.app/Contents/Frameworks/Cursor Helper (Plugin).app/Contents/MacOS/Cursor Helper (Plugin)"), (31, 30, "geniuz"),
        (40, 90, "node"), (41, 40, "geniuz"), (50, 90, "codex"), (51, 50, "geniuz"),
        (70, 90, "/Users/sam/.local/share/claude/versions/claude.app/Contents/MacOS/claude"), (71, 70, "geniuz"), (60, 1, "geniuz"),
        (72, 90, "/home/sam/.local/share/claude/versions/2.1.50"), (73, 72, "geniuz"), (24, 20, "npm exec geniuz"), (25, 24, "geniuz"),
        (80, 1, "systemd"), (81, 80, "geniuz"), (82, 1, "sshd"), (83, 82, "geniuz"), (84, 1, "tmux: server"), (85, 84, "geniuz"),
        (86, 1, "MainThread"), (87, 86, "geniuz"), (88, 1, "login"), (89, 88, "geniuz"),
        (92, 1, "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal"), (93, 94, "geniuz"), (94, 92, "/bin/zsh"), (95, 90, "geniuz"),
        (96, 90, "/opt/homebrew/Frameworks/Python.framework/Versions/3.15/Resources/Python.app/Contents/MacOS/Python"), (97, 96, "geniuz"),
        (98, 1, "/Applications/WezTerm.app/Contents/MacOS/wezterm-gui"), (99, 98, "geniuz"),
        (100, 1, "/Applications/Codex.app/Contents/MacOS/Codex"), (101, 100, "geniuz"),
        // Claude Desktop on Linux: no bundle, a helper for each server, and programs of its own name.
        (110, 105, "claude-desktop"), (111, 110, "disclaimer"), (112, 111, "geniuz.bin"), (113, 110, "claude-desktop"), (114, 113, "disclaimer"), (115, 114, "geniuz.bin"),
        (105, 1, "systemd"),
        (90, 1, "-zsh"),
    ];
    let up = |pid: u32| {
        let parent = all.iter().find(|p| p.0 == pid)?.1;
        Some((parent, all.iter().find(|p| p.0 == parent).map_or("launchd", |p| p.2).to_string()))
    };
    let app = |pid| app_of(pid, &up, &|pid| (pid == 20).then(|| PathBuf::from("/Users/sam/Dev/garden")));
    let is = |program: u32, name: &'static str, place: Option<&str>| Some((program, Some(AppFound { name, other: None, place: place.map(String::from) })));
    assert_eq!(app(12), is(10, "Claude Desktop", None));
    assert_eq!(app(21), is(20, "Claude Code", Some("garden")));
    assert_eq!(app(23), is(20, "Claude Code", Some("garden")), "through a launcher");
    assert_eq!(app(25), is(20, "Claude Code", Some("garden")), "through a package's runner");
    assert_eq!(app(31), Some((30, Some(AppFound { name: "", other: Some("Cursor".into()), place: None }))), "an app by its bundle");
    assert_eq!(app(51), is(50, "Codex", None));
    assert_eq!((app(112), app(115)), (is(110, "Claude Desktop", None), is(110, "Claude Desktop", None)), "on Linux, each server by a helper");
    assert_eq!(app(101), is(100, "Codex app", None));
    assert_eq!(app(71), is(70, "Claude Code", None));
    assert_eq!(app(73), is(72, "Claude Code", None), "a version of it is a file named for its number");
    // What a person can't quit, or mustn't on this account, is not named.
    for pid in [41, 60, 81, 83, 85, 87, 89, 93, 95, 97, 99] {
        assert_eq!(app(pid).and_then(|(_, name)| name), None, "{pid}");
    }
    assert_eq!(app(41), Some((40, None)), "but which program it is can be told, so that it counts once");
    // The two looks at the system itself, at this program.
    let me = std::process::id();
    assert_eq!(parent_of(me).unwrap().0, std::os::unix::process::parent_id());
    assert_eq!(working_dir(me).map(|d| canonical(&d)), Some(canonical(&std::env::current_dir().unwrap())));
}

/// Which running programs are the one installed now: from the same installation, of the
/// kinds that hold no folder open, and started after its file was put in place. An app
/// replaced while it runs keeps its name and path, and only its start tells.
#[cfg(unix)]
#[test]
fn a_program_started_before_the_update_is_told_from_one_started_after() {
    use super::first::{is_current, parse_etime};
    use std::time::{Duration, SystemTime};
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("Geniuz.app/Contents");
    let inner = app.join("Resources/Geniuz.app/Contents/MacOS");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::create_dir_all(app.join("MacOS")).unwrap();
    let (cli, menu, window) = (app.join("Resources/geniuz"), app.join("MacOS/Geniuz"), inner.join("geniuz-dashboard"));
    let elsewhere = tmp.path().join("geniuz");
    for f in [&cli, &menu, &window, &elsewhere] {
        std::fs::write(f, "program").unwrap();
    }
    let own = canonical(&window);
    let (after, before) = (SystemTime::now() + Duration::from_secs(60), SystemTime::now() - Duration::from_secs(60));
    for (exe, args) in [(&cli, "/usr/local/bin/geniuz mcp serve"), (&menu, "/x/Geniuz"), (&window, "/x/geniuz-dashboard")] {
        assert!(is_current(&own, exe, args, after), "{args}");
        assert!(!is_current(&own, exe, args, before), "{args}: running since before the update");
    }
    assert!(!is_current(&own, &cli, "geniuz watch", after), "it has a folder open while it runs");
    assert!(!is_current(&own, &elsewhere, "geniuz mcp serve", after), "another installation");
    assert!(!is_current(&own, &app.join("gone"), "geniuz mcp serve", after));
    for (text, secs) in [("00:07", 7), ("12:34", 754), ("01:02:03", 3723), ("2-00:00:01", 172801)] {
        assert_eq!(parse_etime(text), Some(Duration::from_secs(secs)), "{text}");
    }
    assert_eq!(parse_etime("soon"), None);
}

/// Where its own name can't be written once it has moved, a folder made again has moved
/// all the same: the answer says that two folders have the name, and so does the scan a
/// list is made from, with nothing left at the root to say it of. Renamed, neither does.
#[test]
fn a_folder_made_again_whose_name_cant_be_written_is_moved_and_the_clash_is_told() {
    let (_tmp, reg, root, _first_id) = root_with_a_memory();
    moved(move_first(&reg));
    let _ = std::fs::remove_file(&root);
    reg.take_guards_down();
    let again = reg.ensure_default().unwrap();
    assert!(reg.scan().first_name_clashes());
    Connection::open(&again)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_new_name BEFORE INSERT ON _meta WHEN NEW.value LIKE '%older Geniuz%'
             BEGIN SELECT RAISE(ABORT, 'not now'); END;",
        )
        .unwrap();
    let FirstMove::Moved { uuid, name, to, made_again, name_clash, .. } = move_first(&reg) else { panic!("not moved") };
    assert!(to.is_file() && made_again && name_clash, "made again {made_again}, clash {name_clash}");
    assert_eq!(name, DEFAULT_NAME);
    assert!(reg.at_root().is_none());
    assert!(reg.scan().first_name_clashes(), "a list says so too");
    assert!(reg.find(DEFAULT_NAME).unwrap_err().contains("More than one folder"));
    reg.rename(&uuid, "Older window").unwrap();
    assert!(!reg.scan().first_name_clashes());
    assert!(reg.find(DEFAULT_NAME).is_ok());
}

/// The scan tells a clash of the name as a lookup by that name does: a blocked folder
/// called "My memory" is said first there, as blocked, and is no clash here.
#[test]
fn a_blocked_folder_called_my_memory_is_not_told_as_a_clash() {
    let (_tmp, reg, _root, _) = root_with_a_memory();
    let mut scan = reg.scan();
    let mut other = scan.folders[0].clone();
    other.db_path = reg.home.join("elsewhere").join(DB_FILE);
    scan.folders.push(other.clone());
    assert!(scan.first_name_clashes());
    scan.blocked.push(Blocked {
        uuid: other.uuid.clone(),
        name: DEFAULT_NAME.to_string(),
        db_path: other.db_path.clone(),
        other: other.db_path,
        reason: "has a copy".to_string(),
    });
    assert!(!scan.first_name_clashes());
}

/// A root file an older Geniuz made after the move keeps its name when no other folder
/// is called "My memory": the person may have renamed the first and gone on using it.
#[test]
fn a_root_file_made_again_keeps_its_name_when_no_other_folder_has_it() {
    let (_tmp, reg, root, first_id) = root_with_a_memory();
    moved(move_first(&reg));
    reg.rename(&first_id, "Original memory").unwrap();
    let _ = std::fs::remove_file(&root);
    reg.take_guards_down();
    let again = reg.ensure_default().unwrap();
    add_memory(&again, M2);
    let again_id = read_identity(&again).unwrap().uuid;
    let FirstMove::Moved { uuid: got, made_again, name_clash, .. } = move_first(&reg) else { panic!("not moved") };
    assert_eq!(got, again_id);
    assert!(made_again && !name_clash, "made again {made_again}, clash {name_clash}");
    assert_eq!(reg.find(DEFAULT_NAME).unwrap().uuid, again_id, "still called My memory");
    assert_eq!(reg.find("Original memory").unwrap().uuid, first_id);
}

/// A directory already named by the folder's ID, with something in it: nothing moves,
/// and the folder at the root is still read where it is.
#[test]
fn the_first_folder_stays_at_the_root_when_its_directory_name_is_taken() {
    let (_tmp, reg, db, uuid) = root_with_a_memory();
    std::fs::create_dir(reg.home.join(&uuid)).unwrap();
    std::fs::write(reg.home.join(&uuid).join("notes.txt"), "someone's").unwrap();
    let (why, _) = refused(move_first(&reg));
    assert!(why.contains("already there"), "{why}");
    assert!(db.is_file());
    assert_eq!(memory_ids(&db), [M1.to_lowercase()]);
    assert_eq!(std::fs::read_to_string(reg.home.join(&uuid).join("notes.txt")).unwrap(), "someone's");
}

/// Another program changing the folders holds the lock: the command waits a moment, then
/// refuses, and moves it once the lock is free.
#[test]
fn a_busy_registry_refuses_the_move_and_it_is_made_once_free() {
    let (_tmp, reg, db, uuid) = root_with_a_memory();
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(reg.home.join(LOCK_FILE)).unwrap();
    lock.lock().unwrap();
    let (why, _) = refused(move_first(&reg));
    assert!(why.contains("changing the folders"), "{why}");
    assert!(db.is_file(), "still at the root");
    drop(lock);
    assert_eq!(moved(move_first(&reg)).0, uuid);
}

/// A link at the root that Geniuz didn't make is not followed or moved.
#[cfg(unix)]
#[test]
fn a_link_at_the_root_is_left_where_it_is() {
    let (tmp, reg) = setup_fresh();
    let elsewhere = tmp.path().join("elsewhere.db");
    crate::db::DatabaseManager::new(&elsewhere.to_string_lossy()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, reg.home.join(DB_FILE)).unwrap();
    let (why, _) = refused(move_first(&reg));
    assert!(why.contains("link Geniuz didn't make"), "{why}");
    assert!(std::fs::symlink_metadata(reg.home.join(DB_FILE)).unwrap().file_type().is_symlink());
}

/// A root file whose folder ID is not a folder ID (a path, written by hand or by another
/// program) is never made a directory's name or the note's words: it stays at the root,
/// and nothing is put outside the data directory.
#[test]
fn a_root_file_whose_folder_id_is_not_a_folder_id_stays_where_it_is() {
    for odd in ["../escaped", "/tmp/escaped", "13625F6B"] {
        let (tmp, reg, db, _) = root_with_a_memory();
        open_read_write(&db).unwrap().execute("UPDATE _meta SET value = ?1 WHERE key = 'folder_uuid'", [odd]).unwrap();
        let (why, _) = refused(move_first(&reg));
        assert!(why.contains("can't read"), "{odd}: {why}");
        assert!(std::fs::symlink_metadata(&db).unwrap().is_file(), "{odd}: still at the root");
        assert!(!tmp.path().join("escaped").exists(), "{odd}: nothing outside the data directory");
        assert!(reg.first_noted().is_none(), "{odd}: no note");
        let entries: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(entries.iter().all(|n| !reg.home.join(n).is_dir() || n == "run"), "{odd}: {entries:?}");
    }
}

/// A folder ID written in lower case is the same ID: the folder moves into a directory
/// named by the ID as Geniuz writes it, the note names it, and a read that names no
/// folder still finds it. A note naming it in the other case doesn't make it a folder
/// an older Geniuz made again.
#[test]
fn a_first_folder_whose_id_is_in_lower_case_moves_and_is_still_read_by_default() {
    let (_tmp, reg, db, uuid) = root_with_a_memory();
    let upper = uuid.to_uppercase();
    let lower = upper.to_lowercase();
    open_read_write(&db).unwrap().execute("UPDATE _meta SET value = ?1 WHERE key = 'folder_uuid'", [&lower]).unwrap();
    // A note already written by a move that stopped before the rename.
    std::fs::write(reg.home.join(super::first::FIRST_FOLDER_FILE), format!("{upper}\n")).unwrap();
    assert_eq!(moved(move_first(&reg)).0, upper);
    let to = reg.home.join(&upper).join(DB_FILE);
    assert_eq!(read_identity(&to).unwrap().name, DEFAULT_NAME, "not renamed as one made again");
    assert_eq!(reg.first_noted().as_deref(), Some(upper.as_str()));
    assert_eq!(reg.resolve(None, None, None).unwrap(), to);
}

/// A move that stopped after making the folder's directory and before the rename leaves
/// that directory empty: the next run uses it.
#[test]
fn an_empty_directory_left_by_a_stopped_move_is_used() {
    let (_tmp, reg, _db, uuid) = root_with_a_memory();
    std::fs::write(reg.home.join(super::first::FIRST_FOLDER_FILE), format!("{uuid}\n")).unwrap();
    std::fs::create_dir(reg.home.join(&uuid)).unwrap();
    // Until then, the folder is read where it is.
    assert_eq!(reg.resolve(None, None, None).unwrap(), reg.home.join(DB_FILE));
    assert_eq!(moved(move_first(&reg)).0, uuid);
    assert_eq!(memory_ids(&reg.home.join(&uuid).join(DB_FILE)), [M1.to_lowercase()]);
    assert_eq!(reg.resolve(None, None, None).unwrap(), reg.home.join(&uuid).join(DB_FILE));
}

/// With the first folder moved, an empty memory.db at the root is one an older Geniuz's
/// start left. Once it has stayed empty a few seconds, a scan renames it where nothing
/// opens it (never deleted), with no person needed; one made a moment ago is left, and
/// the command says so. Where the link can stand, it takes the old name in the same step.
#[test]
fn an_empty_root_file_left_after_the_move_is_set_aside_by_a_scan() {
    let (_tmp, reg, root, _) = root_with_a_memory();
    moved(move_first(&reg));
    let first = reg.resolve(None, None, None).unwrap();
    let _ = std::fs::remove_file(&root);
    reg.take_guards_down();
    std::fs::write(&root, b"").unwrap();
    reg.scan();
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file(), "a new one is left alone");
    assert_eq!(reg.at_root(), Some(super::first::AtRoot::Empty(root.clone())));
    let (why, _) = refused(move_first(&reg));
    assert!(why.contains("a moment ago"), "{why}");
    age(&root, std::time::Duration::from_secs(60));
    // A scan that finds the folders' lock held leaves this to the next one. A child
    // process another test starts can hold it for a moment.
    let mut scan = reg.scan();
    for _ in 0..40 {
        if !matches!(reg.at_root(), Some(super::first::AtRoot::Empty(_))) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        scan = reg.scan();
    }
    let aside: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten().map(|e| e.path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("memory.db.empty-")).collect();
    let [aside] = aside.as_slice() else { panic!("{aside:?}") };
    assert_eq!(std::fs::metadata(aside).unwrap().len(), 0, "kept, as it was");
    #[cfg(unix)]
    {
        assert_eq!(canonical(&root), canonical(&first), "the link is back");
        for g in guard_paths(&reg) {
            assert_guard_or_nothing(&g);
        }
    }
    #[cfg(not(unix))]
    assert!(!root.exists());
    assert!(scan.first_folder_problem.is_none() && scan.unreadable.is_empty(), "{:?} {:?}", scan.first_folder_problem, scan.unreadable);
    assert_eq!(scan.folders.len(), 1);
    assert_eq!(reg.resolve(None, None, None).unwrap(), first);
    assert_eq!(reg.at_root(), None);
    assert!(matches!(move_first(&reg), FirstMove::Already { .. }));
}

/// GENIUZ_DB naming the first folder's old place, once it has moved and where no link
/// stands, means the first folder: nothing new is made there.
#[test]
fn geniuz_db_naming_the_old_root_path_reads_the_first_folder() {
    let (_tmp, reg, root, _) = root_with_a_memory();
    moved(move_first(&reg));
    let first = reg.resolve(None, None, None).unwrap();
    let _ = std::fs::remove_file(&root);
    let named = root.to_string_lossy().into_owned();
    assert_eq!(reg.resolve(None, Some(&named), None).unwrap(), first);
    let _ = std::fs::remove_file(&root);
    let dotted = reg.home.join(".").join(DB_FILE).to_string_lossy().into_owned();
    assert_eq!(canonical(&reg.resolve(None, Some(&dotted), None).unwrap()), canonical(&first));
    assert!(!std::fs::symlink_metadata(&root).is_ok_and(|m| m.is_file()), "nothing made there");
    let elsewhere = reg.home.join("mine.db").to_string_lossy().into_owned();
    assert_eq!(reg.resolve(None, Some(&elsewhere), None).unwrap(), PathBuf::from(&elsewhere));
    // With the old layout, the root path is the root file, as always.
    let (_tmp, reg, root, _) = root_with_a_memory();
    let named = root.to_string_lossy().into_owned();
    assert_eq!(reg.resolve(None, Some(&named), None).unwrap(), root);
}

/// Why the root is guarded: a program opens the root path (which takes no
/// lock), the move happens, then the program carries on under the old name. With the
/// guards every statement it makes fails, and nothing is written anywhere. Without them
/// (the second half) the same connection starts a `-wal` at the root and keeps into it,
/// and the folder at its own path never sees that memory.
#[cfg(unix)]
#[test]
fn a_program_that_opened_the_root_path_before_the_move_fails_and_writes_nothing() {
    let rw = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    let writer = Connection::open_with_flags(&root, rw).unwrap();
    let reader = Connection::open_with_flags(&root, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).unwrap();
    assert_eq!(moved(move_first(&reg)).0, uuid, "opening takes no lock, so the move happens");
    let to = reg.home.join(&uuid).join(DB_FILE);
    assert!(writer.execute_batch("PRAGMA journal_mode=WAL;").is_err(), "a 5.3.0 open sets WAL mode first: refused");
    assert!(writer.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M2]).is_err());
    assert!(reader.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).is_err(), "a reader fails too");
    for g in guard_paths(&reg) {
        assert_guard_or_nothing(&g);
    }
    assert_eq!(memory_ids(&to), [M1.to_lowercase()]);
    drop((writer, reader));

    // The same without the guards.
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    let writer = Connection::open_with_flags(&root, rw).unwrap();
    moved(move_first(&reg));
    reg.take_guards_down();
    writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;").unwrap();
    writer.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M2]).unwrap();
    let stray = std::fs::metadata(reg.home.join(format!("{DB_FILE}-wal"))).unwrap();
    assert!(stray.is_file() && stray.len() > 32, "a -wal at the root, holding the keep, for a file that is elsewhere");
    let mut seen = memory_ids(&reg.home.join(&uuid).join(DB_FILE));
    seen.sort();
    assert_ne!(seen, [M1.to_lowercase(), M2.to_lowercase()], "the folder doesn't see the memory as its own");
}

/// A connection already open in WAL mode (one that has read) keeps the file where it is:
/// leaving WAL mode is refused, and no guard, directory, link or backup is made.
#[test]
fn a_connection_open_in_wal_mode_keeps_the_file_at_the_root_and_nothing_is_made() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    let held = Connection::open(&root).unwrap();
    held.pragma_update(None, "journal_mode", "WAL").unwrap();
    held.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap();
    let (why, _) = refused(move_first(&reg));
    assert!(why.contains("open in another program"), "{why}");
    for g in guard_paths(&reg) {
        assert!(std::fs::symlink_metadata(&g).map_or(true, |m| m.is_file()), "no guard made: {}", g.display());
    }
    assert!(!reg.home.join(&uuid).exists() && !reg.home.join(super::first::BACKUP_DIR).exists());
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file());
    held.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M2]).unwrap();
    assert_eq!(memory_ids(&root).len(), 2);
}

/// Between leaving WAL mode and taking the lock, another program opens the file and puts
/// it back in WAL mode. Still open, the lock can't be had; closed, the mode is asked again
/// under the lock and isn't DELETE. Either way nothing is moved or made, and the next
/// run, with nobody there, moves it.
#[test]
fn a_file_put_back_in_wal_mode_while_it_was_being_taken_is_not_moved() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    let wal = |c: &Connection| c.pragma_update(None, "journal_mode", "WAL").unwrap();
    let err = super::first::hold_alone(&root, || wal(&Connection::open(&root).unwrap())).unwrap_err();
    assert!(err.contains("put back in WAL mode"), "{err}");
    let mut other = None;
    let err = super::first::hold_alone(&root, || {
        let c = Connection::open(&root).unwrap();
        wal(&c);
        c.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap();
        other = Some(c);
    })
    .unwrap_err();
    assert!(err.contains("open in another program"), "{err}");
    drop(other);
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file());
    assert!(!reg.home.join(&uuid).exists());
    for g in guard_paths(&reg) {
        assert!(!g.is_dir(), "no guard: {}", g.display());
    }
    assert_eq!(memory_ids(&root), [M1.to_lowercase()]);
    assert_eq!(moved(move_first(&reg)).0, uuid);
}

/// Refused after it has left WAL mode, the file is put back in it. Another connection
/// opens it in between and reads: the hold is refused after its wait, and the mode is set
/// again once that connection has let go.
#[test]
fn a_file_that_cant_be_held_is_put_back_in_wal_mode() {
    let (_tmp, _reg, root, _uuid) = root_with_a_memory();
    let mode = || Connection::open(&root).unwrap().query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!(mode(), "wal");
    let mut letting_go = None;
    let waits = [std::time::Duration::from_millis(300), std::time::Duration::from_secs(30)];
    let between = || {
        assert_eq!(mode(), "delete", "it has left WAL mode here");
        let reading = Connection::open(&root).unwrap();
        reading.execute_batch("BEGIN; SELECT count(*) FROM memories;").unwrap();
        // Far longer than the hold waits here, far shorter than the wait to put it back.
        letting_go = Some(std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            drop(reading);
        }));
    };
    let err = super::first::hold_alone_waiting(&root, between, waits[0], waits[1]).unwrap_err();
    assert!(err.contains("open in another program"), "{err}");
    letting_go.unwrap().join().unwrap();
    assert_eq!(mode(), "wal");
}

/// Held alone: the file is out of WAL mode, with no `-wal`, `-shm` or `-journal` beside
/// it, no other connection can read or write it until the hold is let go, and a backup
/// can be taken through the holding connection.
#[test]
fn a_file_held_for_its_move_is_out_of_wal_mode_and_nobody_else_can_read_it() {
    let (tmp, reg, root, _uuid) = root_with_a_memory();
    let held = super::first::hold_alone(&root, || {}).unwrap();
    for end in ["-wal", "-shm", "-journal"] {
        assert!(!reg.home.join(format!("{DB_FILE}{end}")).exists(), "{end} beside the held file");
    }
    let other = Connection::open(&root).unwrap();
    other.busy_timeout(std::time::Duration::ZERO).unwrap();
    assert!(other.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).is_err(), "nobody else reads");
    assert!(other.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M2]).is_err(), "nor writes");
    let mut copy = Connection::open(tmp.path().join("copy.db")).unwrap();
    rusqlite::backup::Backup::new(&held, &mut copy).unwrap().run_to_completion(64, std::time::Duration::ZERO, None).unwrap();
    assert!(other.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).is_err(), "still nobody else, after the copy");
    for end in ["-wal", "-shm", "-journal"] {
        assert!(!reg.home.join(format!("{DB_FILE}{end}")).exists(), "{end} beside the held file after the copy");
    }
    drop(held);
    assert_eq!(other.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(copy.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

/// Any of the guards' names already there, as anything: the move is given up, the file
/// stays at the root and is still kept in there, nothing of the move is left made, and
/// what was there is untouched.
#[cfg(unix)]
#[test]
fn a_guard_name_already_taken_gives_the_move_up() {
    for name in super::first::GUARDS {
        for kind in ["a directory holding something", "a link"] {
            let (tmp, reg, root, uuid) = root_with_a_memory();
            out_of_wal(&root);
            let taken = reg.home.join(name);
            match kind {
                "a link" => std::os::unix::fs::symlink(tmp.path().join("nowhere"), &taken).unwrap(),
                _ => {
                    std::fs::create_dir(&taken).unwrap();
                    std::fs::write(taken.join("notes.txt"), "someone's").unwrap();
                }
            }
            let (why, _) = refused(move_first(&reg));
            // With a directory at `-wal` or `-journal`, SQLite can't read the file at all,
            // so the move stops earlier, when the file is identified. A link leading
            // nowhere isn't seen by SQLite, and is found by the guards.
            let early = name != "memory.db-shm" && kind != "a link";
            let expect = if early { "Couldn't identify" } else { "already there" };
            assert!(why.contains(expect), "{name}, {kind}: {why}");
            assert!(std::fs::symlink_metadata(&root).unwrap().is_file(), "{name}, {kind}: still at the root");
            assert!(!reg.home.join(&uuid).exists(), "{name}, {kind}: no directory made");
            for g in guard_paths(&reg) {
                if g != taken {
                    assert!(std::fs::symlink_metadata(&g).is_err(), "{name}, {kind}: {} left made", g.display());
                }
            }
            match kind {
                "a link" => assert!(std::fs::symlink_metadata(&taken).unwrap().file_type().is_symlink()),
                _ => assert_eq!(std::fs::read_to_string(taken.join("notes.txt")).unwrap(), "someone's"),
            }
            if name == "memory.db-shm" {
                add_memory(&root, M2);
                assert_eq!(memory_ids(&root).len(), 2, "{name}, {kind}: still kept in where it is");
            }
        }
    }
}

/// A move stopped (the program killed) after the guards and the directory were made, but
/// before the rename: the file is still at the root, and the guards would keep everyone
/// from writing to it. The next scan takes them away, as they guard nothing, and moves
/// nothing: the file is used where it is until the command is run again, which moves it.
#[cfg(unix)]
#[test]
fn a_move_stopped_before_the_rename_has_its_guards_taken_away_by_the_next_scan() {
    for with_note in [true, false] {
        let (_tmp, reg, root, uuid) = root_with_a_memory();
        out_of_wal(&root);
        if with_note {
            std::fs::write(reg.home.join(super::first::FIRST_FOLDER_FILE), format!("{uuid}\n")).unwrap();
            std::fs::create_dir(reg.home.join(&uuid)).unwrap();
        }
        for g in guard_paths(&reg) {
            std::fs::create_dir(&g).unwrap();
        }
        // As it is, the file can't be written to.
        assert!(Connection::open(&root).unwrap().execute_batch("PRAGMA journal_mode=WAL;").is_err());
        reg.scan();
        for g in guard_paths(&reg) {
            assert!(std::fs::symlink_metadata(&g).is_err(), "note: {with_note}: {} still there", g.display());
        }
        assert!(std::fs::symlink_metadata(&root).unwrap().is_file(), "note: {with_note}: not moved by a scan");
        add_memory(&root, M2);
        assert_eq!(memory_ids(&root).len(), 2, "note: {with_note}: kept in where it is");
        assert_eq!(reg.resolve(None, None, None).unwrap(), root);
        assert_eq!(moved(move_first(&reg)).0, uuid, "note: {with_note}");
        let to = reg.home.join(&uuid).join(DB_FILE);
        assert_eq!(memory_ids(&to).len(), 2);
        assert_eq!(canonical(&root), canonical(&to));
    }
}

/// A move stopped while the command held the folders' lock is never taken for a stopped
/// one: a scan leaves the guards of a move still under way.
#[cfg(unix)]
#[test]
fn a_scan_leaves_the_guards_of_a_move_still_under_way() {
    let (_tmp, reg, root, _uuid) = root_with_a_memory();
    out_of_wal(&root);
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(reg.home.join(LOCK_FILE)).unwrap();
    lock.lock().unwrap();
    for g in guard_paths(&reg) {
        std::fs::create_dir(&g).unwrap();
    }
    reg.scan();
    for g in guard_paths(&reg) {
        assert!(g.is_dir(), "{} taken away under a move", g.display());
    }
    drop(lock);
    reg.scan();
    for g in guard_paths(&reg) {
        assert!(std::fs::symlink_metadata(&g).is_err(), "{} still there", g.display());
    }
}

/// Stopped after the rename, before the link: the next scan leaves the link, and the
/// guards stay their hour.
#[cfg(unix)]
#[test]
fn a_move_stopped_after_the_rename_gets_its_link_and_keeps_its_guards() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    out_of_wal(&root);
    std::fs::write(reg.home.join(super::first::FIRST_FOLDER_FILE), format!("{uuid}\n")).unwrap();
    for g in guard_paths(&reg) {
        std::fs::create_dir(&g).unwrap();
    }
    std::fs::create_dir(reg.home.join(&uuid)).unwrap();
    let to = reg.home.join(&uuid).join(DB_FILE);
    std::fs::rename(&root, &to).unwrap();
    reg.scan();
    assert_eq!(canonical(&root), canonical(&to));
    for g in guard_paths(&reg) {
        assert_guard_or_nothing(&g);
    }
    assert_eq!(reg.resolve(None, None, None).unwrap(), to);
    assert!(matches!(move_first(&reg), FirstMove::Already { .. }));
}

/// The guards live exactly as long as the link: no clock. Aged far past any hour, they
/// stand while the link does, and a missing one is put back. When the link goes (the
/// first folder archived), they go with it, in the same scan; when it comes back, so do
/// they. Only an empty directory is ever taken away: something else by one of those
/// names is someone's.
#[cfg(unix)]
#[test]
fn guards_live_exactly_as_long_as_the_link() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    moved(move_first(&reg));
    let [wal, shm, journal] = <[PathBuf; 3]>::try_from(guard_paths(&reg)).unwrap();
    for g in [&wal, &shm, &journal] {
        age(g, std::time::Duration::from_secs(30 * 24 * 3600));
    }
    reg.scan();
    for g in [&wal, &shm, &journal] {
        assert_guard_or_nothing(g);
    }
    std::fs::remove_dir(&shm).unwrap();
    reg.scan();
    assert_guard_or_nothing(&shm);
    assert!(std::fs::symlink_metadata(&root).unwrap().file_type().is_symlink(), "the link stands");

    reg.archive(&uuid).unwrap();
    reg.scan();
    assert!(std::fs::symlink_metadata(&root).is_err(), "the link is gone");
    for g in [&wal, &shm, &journal] {
        assert!(std::fs::symlink_metadata(g).is_err(), "{} stays without its link", g.display());
    }
    reg.restore(&uuid).unwrap();
    reg.scan();
    assert!(std::fs::symlink_metadata(&root).unwrap().file_type().is_symlink(), "the link is back");
    for g in [&wal, &shm, &journal] {
        assert_guard_or_nothing(g);
    }

    // One holding something, and a file by one of the names, are left as they are.
    std::fs::write(shm.join("notes.txt"), "someone's").unwrap();
    std::fs::remove_dir(&wal).unwrap();
    std::fs::write(&wal, "someone's").unwrap();
    reg.archive(&uuid).unwrap();
    reg.scan();
    assert!(shm.join("notes.txt").is_file());
    assert_eq!(std::fs::read_to_string(&wal).unwrap(), "someone's");
}

/// Runs `scan` with this thread's refused tries for the folders' lock counted, calling
/// `when_refused` at each: how a test lets its own hold go at a known point.
#[cfg(unix)]
fn counting_refusals(mut when_refused: impl FnMut() + 'static, scan: impl FnOnce()) -> usize {
    let refused = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = refused.clone();
    super::first::WHEN_REFUSED.with(|told| {
        *told.borrow_mut() = Some(Box::new(move || {
            count.set(count.get() + 1);
            when_refused();
        }))
    });
    scan();
    super::first::WHEN_REFUSED.with(|told| *told.borrow_mut() = None);
    refused.get()
}

/// The folders' lock held for a moment doesn't put the tidy off to the next scan. A
/// program being started holds a copy of every file its parent has open, the lock file
/// among them, until it is under way: so a lock this program let go can be refused for an
/// instant while another thread starts one. Here the lock is held when the scan first
/// tries, and let go at that refusal: the scan's second try gets it. With one try, the
/// scan left the link, and the tests of the link failed now and then when run beside
/// tests that start programs.
///
/// No clock decides the order: the hold is let go from inside the refused try. (It was
/// first let go by a timer of a thirtieth of a second, raced against the second try a
/// tenth of a second on, and a busy computer ran the timer late: a reviewer measured 8
/// failures in 400 runs.) The hold itself is taken with many tries, since a test beside
/// this one may be starting a program just as `archive` lets the lock go.
#[cfg(unix)]
#[test]
fn a_lock_held_for_a_moment_doesnt_put_the_tidy_off() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    moved(move_first(&reg));
    reg.archive(&uuid).unwrap();
    assert!(std::fs::symlink_metadata(&root).is_ok(), "archiving leaves the link to the scan");

    let held = std::rc::Rc::new(std::cell::RefCell::new(reg.folders_lock(20)));
    assert!(held.borrow().is_some(), "nothing else has the lock");
    let letting_go = held.clone();
    let refused = counting_refusals(move || drop(letting_go.borrow_mut().take()), || {
        reg.scan();
    });
    assert_eq!(refused, 1, "the first try met the hold, and the second got the lock");
    assert!(std::fs::symlink_metadata(&root).is_err(), "the link went in that scan, not a later one");
    for g in guard_paths(&reg) {
        assert!(std::fs::symlink_metadata(&g).is_err(), "{} stays without its link", g.display());
    }
}

/// A scan made inside a change to the folders doesn't ask for the lock the change holds:
/// it would be refused, and each refusal now costs a tenth of a second, which a window
/// would show as a stall. The tidy waits for the next scan outside the change, as it
/// always did.
#[cfg(unix)]
#[test]
fn a_scan_inside_a_change_doesnt_wait_for_the_lock_the_change_holds() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    moved(move_first(&reg));
    reg.archive(&uuid).unwrap();
    assert!(std::fs::symlink_metadata(&root).is_ok(), "a tidy is waiting: the link leads nowhere");

    assert!(!reg.holds_folders_lock());
    let refused = counting_refusals(|| {}, || {
        reg.with_registry_lock(|| {
            assert!(reg.holds_folders_lock());
            reg.scan();
            Ok(())
        })
        .unwrap();
    });
    assert_eq!(refused, 0, "no try was made for a lock this thread already holds");
    assert!(std::fs::symlink_metadata(&root).is_ok(), "the tidy is left for a scan outside the change");
    assert!(!reg.holds_folders_lock(), "and the note of the hold ends with the change");

    // Another data directory's change is no hold on this one.
    let (_other_tmp, other) = setup_fresh();
    other
        .with_registry_lock(|| {
            assert!(!reg.holds_folders_lock());
            Ok(())
        })
        .unwrap();

    reg.scan();
    assert!(std::fs::symlink_metadata(&root).is_err(), "the next scan outside does it");
}

/// While the guards stand and the link is gone (removed by hand, say), an older
/// Geniuz's start can't make a new root file: it is refused, loudly. The empty file its
/// attempt leaves is set aside by the next scan once a few seconds old, and the link
/// takes its place in the same step.
#[cfg(unix)]
#[test]
fn an_older_geniuz_cant_make_a_new_root_file_while_the_guards_stand() {
    let (_tmp, reg, root, _) = root_with_a_memory();
    moved(move_first(&reg));
    let first = reg.resolve(None, None, None).unwrap();
    std::fs::remove_file(&root).unwrap();
    let err = reg.ensure_default().unwrap_err();
    assert!(err.contains("disk I/O error") || err.contains("unable to open"), "{err}");
    assert_eq!(std::fs::metadata(&root).unwrap().len(), 0);
    age(&root, std::time::Duration::from_secs(60));
    reg.scan();
    assert_eq!(canonical(&root), canonical(&first), "the link is back");
    let aside = std::fs::read_dir(&reg.home).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("memory.db.empty-")).unwrap();
    assert_eq!(aside.metadata().unwrap().len(), 0);
}

/// A move killed while writing the note leaves `.first-folder.<its process ID>`. The next
/// one to write the note, under the folders' lock, takes it away; nothing else is touched.
#[test]
fn a_note_left_half_written_by_a_stopped_move_is_taken_away() {
    let (_tmp, reg, _root, uuid) = root_with_a_memory();
    let stopped = reg.home.join(format!(".{}.4242", super::first::FIRST_FOLDER_FILE));
    let others = [format!(".{}.abc", super::first::FIRST_FOLDER_FILE), format!(".{}.", super::first::FIRST_FOLDER_FILE)];
    std::fs::write(&stopped, "half").unwrap();
    for o in &others {
        std::fs::write(reg.home.join(o), "someone's").unwrap();
    }
    assert_eq!(moved(move_first(&reg)).0, uuid);
    assert!(!stopped.exists());
    for o in &others {
        assert!(reg.home.join(o).is_file(), "{o}");
    }
    assert_eq!(reg.first_noted().unwrap(), uuid);
}

/// The other Geniuz programs are found by their file's name, whatever the case, and as
/// Linux shortens it; nothing else is.
#[test]
fn geniuz_programs_are_found_by_name() {
    for yes in ["geniuz", "Geniuz", "geniuz.exe", "GENIUZ.EXE", "geniuz-dashboard", "geniuz-dashboard.exe", "geniuz-dashboar"] {
        assert!(super::first::is_geniuz_program(yes), "{yes}");
    }
    for no in ["geniuz-embed", "geniuz-embed.exe", "geniuzz", "my-geniuz", "Claude", "sqlite3", ""] {
        assert!(!super::first::is_geniuz_program(no), "{no}");
    }
    let tasks = "\"System\",\"4\",\"Services\",\"0\",\"1,234 K\"\r\n\"geniuz.exe\",\"4410\",\"Console\",\"1\",\"9,876 K\"\r\n\"geniuz-dashboard.exe\",\"512\",\"Console\",\"1\",\"50,000 K\"\r\n\"geniuz-embed.exe\",\"77\",\"Console\",\"1\",\"1 K\"\r\n";
    assert_eq!(
        super::first::parse_tasklist(tasks),
        [Running { pid: 4410, program: "geniuz.exe".into() }, Running { pid: 512, program: "geniuz-dashboard.exe".into() }]
    );
    #[cfg(unix)]
    assert_eq!(
        super::first::parse_ps("  1 /sbin/launchd\n 43975 /Applications/Geniuz.app/Contents/Resources/geniuz\n88782 /Applications/Geniuz.app/Contents/MacOS/Geniuz\n 9 /usr/bin/geniuz-embed\n 12 geniuz-dashboar\n 13 geniuz.bin\n"),
        [
            (43975, "/Applications/Geniuz.app/Contents/Resources/geniuz".to_string()),
            (88782, "/Applications/Geniuz.app/Contents/MacOS/Geniuz".to_string()),
            (12, "geniuz-dashboar".to_string()),
            (13, "geniuz.bin".to_string()),
        ]
    );
    // This program is never among the others.
    assert!(super::first::other_geniuz_programs().map_or(true, |l| l.iter().all(|r| r.pid != std::process::id())));
}

/// Where there is no link for older versions (Windows), nothing moves while another
/// Geniuz program runs, or while that can't be told: such a program would make a new,
/// empty first folder at the root once this one had gone. On Mac and Linux they are
/// named, as advice, and the move is made.
#[test]
fn other_geniuz_programs_stop_the_move_only_where_there_is_no_link() {
    let others = || Ok(vec![Running { pid: 4410, program: "geniuz mcp serve".into() }]);
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    let report = reg.move_first_with(&others);
    assert_eq!(report.running, others());
    if cfg!(unix) {
        assert_eq!(moved(report.outcome).0, uuid);
    } else {
        let (why, backup) = refused(report.outcome);
        assert!(why.contains("geniuz mcp serve (process 4410)") && why.contains("Quit them"), "{why}");
        assert_eq!(backup, None);
        assert!(std::fs::symlink_metadata(&root).unwrap().is_file());
        assert!(!reg.home.join(super::first::BACKUP_DIR).exists());
        let (why, _) = refused(reg.move_first_with(&|| Err("tasklist couldn't be run".into())).outcome);
        assert!(why.contains("Couldn't tell"), "{why}");
        assert_eq!(moved(move_first(&reg)).0, uuid);
    }
}

/// What the Windows move rests on: Windows won't rename a file that another program has
/// open through SQLite, which opens every file without letting it be renamed. So a
/// program that opens the file between the command letting it go and the rename stops
/// the move, and it stays where it is.
#[cfg(windows)]
#[test]
fn on_windows_a_file_open_in_sqlite_cant_be_renamed() {
    let (tmp, _reg, root, _) = root_with_a_memory();
    let open = Connection::open(&root).unwrap();
    open.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap();
    let err = std::fs::rename(&root, tmp.path().join("elsewhere.db")).unwrap_err();
    assert!(root.is_file(), "still there: {err}");
    // Open but idle, between statements, as a long-running program holds it: the same.
    let idle = Connection::open(&root).unwrap();
    drop(open);
    assert!(std::fs::rename(&root, tmp.path().join("elsewhere.db")).is_err());
    drop(idle);
    std::fs::rename(&root, tmp.path().join("elsewhere.db")).unwrap();
}

/// On Windows the move leaves no link and no guards. An older Geniuz started afterwards
/// finds no memory.db at the root and makes a new, empty one, with an ID of its own: this
/// version still reads the moved folder when none is named, names the new one in
/// `folder list`, and finds "My memory" as two folders until the command has moved the
/// new one, which it does whether or not it holds anything.
#[cfg(windows)]
#[test]
fn on_windows_an_older_geniuz_started_after_the_move_makes_a_new_root_file() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    let FirstMove::Moved { linked, to, .. } = move_first(&reg) else { panic!("not moved") };
    assert!(!linked && !root.exists());
    for g in guard_paths(&reg) {
        assert!(!g.exists(), "{}", g.display());
    }
    assert_eq!(reg.resolve(None, None, None).unwrap(), to);
    let again = reg.ensure_default().unwrap();
    assert_eq!(again, root);
    assert_ne!(read_identity(&root).unwrap().uuid, uuid);
    assert_eq!(reg.at_root(), Some(super::first::AtRoot::MadeAgain(root.clone())));
    assert_eq!(reg.resolve(None, None, None).unwrap(), to, "this version still reads the first");
    assert!(reg.find(DEFAULT_NAME).unwrap_err().contains("More than one folder"));
    // The command moves it, empty as it is, and "My memory" names one folder again.
    let again_id = read_identity(&root).unwrap().uuid;
    let (got, _) = moved(move_first(&reg));
    assert_eq!(got, again_id);
    assert!(!root.exists());
    assert_eq!(reg.find(DEFAULT_NAME).unwrap().db_path, to, "\"My memory\" means one folder again");
}

/// A run stopped while it was copying leaves its copy under a hidden name, never under a
/// backup's own: the next run takes that away (and SQLite's journal for it), and leaves
/// everything else in `backups` as it is, earlier backups included.
#[test]
fn a_copy_left_by_a_stopped_run_is_never_taken_for_a_backup_and_is_taken_away() {
    let (_tmp, reg, _root, uuid) = root_with_a_memory();
    let dir = reg.home.join(super::first::BACKUP_DIR);
    std::fs::create_dir(&dir).unwrap();
    let stopped = format!(".first-folder-{}-20261214-220000.db.partial-4242", &uuid[..8]);
    for name in [stopped.clone(), format!("{stopped}-journal")] {
        std::fs::write(dir.join(name), "half a copy").unwrap();
    }
    let keep = ["first-folder-0000ABCD-20261201-120000.db", ".someone's", "notes.txt"];
    for name in keep {
        std::fs::write(dir.join(name), "someone's").unwrap();
    }
    let (_, backup) = moved(move_first(&reg));
    let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    let mut want: Vec<String> = keep.iter().map(|s| s.to_string()).collect();
    want.push(backup.file_name().unwrap().to_string_lossy().into_owned());
    want.sort();
    assert_eq!(left, want);
    for name in keep {
        assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), "someone's");
    }
}

/// A move stopped after giving the file its new name and before the link replaced the
/// old one leaves one file under two names. The next scan puts the link over the root
/// name, as the move would have, and takes away a link left under its hidden name;
/// nothing else at the root is touched, and every memory is in the one folder.
#[cfg(unix)]
#[test]
fn a_move_stopped_between_the_new_name_and_the_link_is_finished_by_the_next_scan() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    out_of_wal(&root);
    std::fs::write(reg.home.join(super::first::FIRST_FOLDER_FILE), format!("{uuid}\n")).unwrap();
    for g in guard_paths(&reg) {
        std::fs::create_dir(&g).unwrap();
    }
    std::fs::create_dir(reg.home.join(&uuid)).unwrap();
    let to = reg.home.join(&uuid).join(DB_FILE);
    std::fs::hard_link(&root, &to).unwrap();
    let stray = reg.home.join(".memory.db.link-4242");
    std::os::unix::fs::symlink(Path::new(&uuid).join(DB_FILE), &stray).unwrap();
    let scan = reg.scan();
    assert_eq!(std::fs::read_link(&root).unwrap(), Path::new(&uuid).join(DB_FILE));
    assert!(std::fs::symlink_metadata(&stray).is_err(), "the hidden link is gone");
    assert!(scan.blocked.is_empty(), "{:?}", scan.blocked);
    assert_eq!(names(&reg), [DEFAULT_NAME]);
    assert_eq!(memory_ids(&to), [M1.to_lowercase()]);
    for g in guard_paths(&reg) {
        assert_guard_or_nothing(&g);
    }
    assert!(matches!(move_first(&reg), FirstMove::Already { .. }));
}

/// The move leaves no moment with nothing at the root: the link replaces the file's old
/// name in one step. Watched from another thread, the root name is always there.
#[cfg(unix)]
#[test]
fn the_root_name_is_never_empty_during_the_move() {
    for _ in 0..20 {
        let (_tmp, reg, root, _) = root_with_a_memory();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen_empty = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let watcher = {
            let (stop, seen_empty, root) = (stop.clone(), seen_empty.clone(), root.clone());
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    if std::fs::symlink_metadata(&root).is_err() {
                        seen_empty.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            })
        };
        moved(move_first(&reg));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        watcher.join().unwrap();
        assert_eq!(seen_empty.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(std::fs::symlink_metadata(&root).unwrap().file_type().is_symlink());
        let leftovers: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with(".memory.db")).collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}

// ---------------------------------------------------------------------------------------
// What a program already running, or a move stopped part way, can meet afterwards.
// ---------------------------------------------------------------------------------------

/// Move, archive the first folder (within the hour, then),
/// a scan, then a start of an older Geniuz. It ended with a 0-byte root file that neither
/// version could read and `move-first` refused for ever. Now the link and its guards go
/// together, the older Geniuz makes a whole first folder at the root, and `move-first`
/// moves that one, rewrites the note to it, and leaves a link that leads to it.
#[cfg(unix)]
#[test]
fn moving_then_archiving_the_first_folder_never_leaves_a_dead_end() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    moved(move_first(&reg));
    reg.archive(&uuid).unwrap();
    reg.scan();
    assert!(std::fs::symlink_metadata(&root).is_err());
    for g in guard_paths(&reg) {
        assert!(std::fs::symlink_metadata(&g).is_err(), "{}", g.display());
    }
    // What every start of a Geniuz before 5.3.1 does.
    let again = reg.ensure_default().unwrap();
    assert!(std::fs::metadata(&again).unwrap().len() > 0, "a whole file, not an empty one");
    add_memory(&again, M2);
    let again_id = read_identity(&again).unwrap().uuid;
    assert_eq!(reg.at_root(), Some(super::first::AtRoot::FirstFolder(root.clone())));
    let FirstMove::Moved { uuid: got, linked, to, .. } = move_first(&reg) else { panic!("not moved") };
    assert_eq!(got, again_id);
    assert!(linked);
    assert_eq!(canonical(&root), canonical(&to), "the link leads to the folder it moved");
    assert_eq!(reg.first_noted().unwrap(), again_id, "the note names the one read when none is named");
    assert_eq!(reg.resolve(None, None, None).unwrap(), to);
    assert!(matches!(move_first(&reg), FirstMove::Already { .. }));
}

/// The same, where the older Geniuz's start was stopped and left an empty root file
/// anyway: a scan sets it aside, with no person needed, and nothing refuses for ever.
#[test]
fn an_empty_root_file_after_an_archived_first_folder_is_set_aside_by_a_scan() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    moved(move_first(&reg));
    reg.archive(&uuid).unwrap();
    reg.scan();
    std::fs::write(&root, b"").unwrap();
    age(&root, std::time::Duration::from_secs(60));
    reg.scan();
    assert!(std::fs::symlink_metadata(&root).is_err(), "set aside; no link, as the folder is archived");
    assert!(std::fs::read_dir(&reg.home).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("memory.db.empty-")));
    assert_eq!(move_first(&reg), FirstMove::Nothing);
    for g in guard_paths(&reg) {
        assert!(std::fs::symlink_metadata(&g).is_err(), "{}", g.display());
    }
}

/// A connection that opened the root path before the move
/// and is used long after. With guards on a clock its writes landed in a root `-wal`
/// nothing reads. Now the guards stand while the link does, however old: every write
/// fails, and nothing is written anywhere.
#[cfg(unix)]
#[test]
fn a_connection_opened_before_the_move_still_fails_long_after() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    let stale = Connection::open_with_flags(&root, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).unwrap();
    moved(move_first(&reg));
    for g in guard_paths(&reg) {
        age(&g, std::time::Duration::from_secs(7 * 24 * 3600));
    }
    for _ in 0..3 {
        reg.scan();
    }
    assert!(stale.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M2]).is_err());
    let _ = stale.execute_batch("PRAGMA journal_mode=WAL;");
    assert!(stale.execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{}')", [M2]).is_err());
    for g in guard_paths(&reg) {
        assert_guard_or_nothing(&g);
    }
    drop(stale);
    assert_eq!(memory_ids(&reg.home.join(&uuid).join(DB_FILE)), [M1.to_lowercase()]);
}

/// After the first folder is archived, a second
/// `move-first` said a link led older versions to the folder when it led nowhere. Now
/// "linked" is said only of a link that leads to a folder, and with nothing at the root
/// there is nothing to move and no link is claimed.
#[cfg(unix)]
#[test]
fn move_first_claims_a_link_only_where_one_leads_to_a_folder() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    moved(move_first(&reg));
    reg.archive(&uuid).unwrap();
    assert_eq!(move_first(&reg), FirstMove::Nothing, "the scan it starts with took the dangling link away");
    assert!(std::fs::symlink_metadata(&root).is_err());
}

/// Setting an empty root file aside left the root name
/// missing for a moment where the link should be. Watched from another thread, it never
/// is now.
#[cfg(unix)]
#[test]
fn setting_an_empty_root_file_aside_never_leaves_the_root_name_missing() {
    for _ in 0..20 {
        let (_tmp, reg, root, _) = root_with_a_memory();
        moved(move_first(&reg));
        std::fs::remove_file(&root).unwrap();
        let _ = reg.ensure_default();
        assert_eq!(std::fs::metadata(&root).unwrap().len(), 0);
        age(&root, std::time::Duration::from_secs(60));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let missing = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let watcher = {
            let (stop, missing, root) = (stop.clone(), missing.clone(), root.clone());
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    if std::fs::symlink_metadata(&root).is_err() {
                        missing.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            })
        };
        reg.scan();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        watcher.join().unwrap();
        assert_eq!(missing.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(std::fs::symlink_metadata(&root).unwrap().file_type().is_symlink());
    }
}

/// One file under two names, the folders' lock held by
/// another program, and guards taken down on a clock, opened the way to two logs over
/// one file. Now, while two names exist, the guards stay, nothing in this version opens
/// the root name, and the scan that gets the lock finishes it.
#[cfg(unix)]
#[test]
fn two_names_with_the_lock_busy_keep_their_guards_and_the_root_name_is_not_opened() {
    let (_tmp, reg, root, uuid) = root_with_a_memory();
    out_of_wal(&root);
    std::fs::write(reg.home.join(super::first::FIRST_FOLDER_FILE), format!("{uuid}\n")).unwrap();
    for g in guard_paths(&reg) {
        std::fs::create_dir(&g).unwrap();
        age(&g, std::time::Duration::from_secs(7 * 24 * 3600));
    }
    std::fs::create_dir(reg.home.join(&uuid)).unwrap();
    let to = reg.home.join(&uuid).join(DB_FILE);
    std::fs::hard_link(&root, &to).unwrap();
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(reg.home.join(LOCK_FILE)).unwrap();
    lock.lock().unwrap();
    let scan = reg.scan();
    for g in guard_paths(&reg) {
        assert_guard_or_nothing(&g);
    }
    assert!(scan.blocked.is_empty(), "the root name isn't read as a second copy: {:?}", scan.blocked);
    assert_eq!(scan.folders.len(), 1);
    assert_eq!(scan.folders[0].db_path, to);
    assert!(!reg.home.join(format!("{DB_FILE}-wal")).is_file() && !reg.home.join(format!("{DB_FILE}-shm")).is_file());
    assert_eq!(reg.resolve(None, None, None).unwrap(), to);
    assert_eq!(reg.at_root(), None);
    drop(lock);
    reg.scan();
    assert_eq!(std::fs::read_link(&root).unwrap(), Path::new(&uuid).join(DB_FILE));
}

/// A checked backup is never removed: one a stopped run left under its checked name is
/// given a name of its own; one still being copied is taken away.
#[test]
fn a_checked_copy_a_stopped_run_left_is_kept_and_named() {
    let (_tmp, reg, _root, uuid) = root_with_a_memory();
    let dir = reg.home.join(super::first::BACKUP_DIR);
    std::fs::create_dir(&dir).unwrap();
    let short = &uuid[..8];
    std::fs::write(dir.join(format!(".first-folder-{short}-20261214-220000.db.checked-77")), "a whole copy").unwrap();
    std::fs::write(dir.join(format!(".first-folder-{short}-20261214-220001.db.partial-78")), "half").unwrap();
    let (_, backup) = moved(move_first(&reg));
    let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    let mut want = vec![format!("first-folder-{short}-20261214-220000-recovered.db"), backup.file_name().unwrap().to_string_lossy().into_owned()];
    want.sort();
    assert_eq!(left, want);
    assert_eq!(std::fs::read_to_string(dir.join(&want.iter().find(|n| n.contains("recovered")).unwrap())).unwrap(), "a whole copy");
}

/// Where there is no link for older versions, the other Geniuz programs are listed
/// again just before the rename: one started during the backup stops the move, and the
/// backup made is kept and named. Elsewhere they are listed once.
#[test]
fn the_other_programs_are_listed_again_just_before_the_rename_where_there_is_no_link() {
    let (_tmp, reg, root, _uuid) = root_with_a_memory();
    let calls = std::cell::Cell::new(0);
    let list = || {
        calls.set(calls.get() + 1);
        if calls.get() == 1 { Ok(Vec::new()) } else { Ok(vec![Running { pid: 77, program: "geniuz mcp serve".into() }]) }
    };
    let outcome = reg.move_first_with(&list).outcome;
    if cfg!(unix) {
        assert_eq!(calls.get(), 1);
        moved(outcome);
    } else {
        assert_eq!(calls.get(), 2);
        let (why, backup) = refused(outcome);
        assert!(why.contains("process 77"), "{why}");
        assert!(backup.unwrap().is_file(), "the backup made is kept");
        assert!(std::fs::symlink_metadata(&root).unwrap().is_file());
        assert_eq!(journal_mode(&root), "wal");
    }
}

/// A move killed while it asked whether the drive can give a file a second name leaves
/// its probe files: the next run, under the folders' lock, takes them away.
/// Anything else by a like name is left.
#[cfg(unix)]
#[test]
fn probes_a_killed_move_left_are_taken_away_by_the_next() {
    let (_tmp, reg, _root, _) = root_with_a_memory();
    for name in [".move-first-probe-4242", ".move-first-probe-4242.2"] {
        std::fs::write(reg.home.join(name), "").unwrap();
    }
    std::fs::write(reg.home.join(".move-first-probe-mine"), "").unwrap();
    std::fs::write(reg.home.join(".move-first-probe-77"), "someone's").unwrap();
    moved(move_first(&reg));
    let mut left: Vec<_> = std::fs::read_dir(&reg.home).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains("probe")).collect();
    left.sort();
    assert_eq!(left, [".move-first-probe-77", ".move-first-probe-mine"]);
}

/// The days of every folder together, by this computer's own days; a folder is opened
/// again only when what it holds has changed.
#[test]
fn what_was_kept_each_day_is_counted_in_every_folder_together() {
    let (_tmp, reg) = setup();
    let a = reg.create("Alpha", "", None).unwrap();
    let b = reg.create("Beta", "", None).unwrap();
    let old = reg.create("Old", "", None).unwrap();
    let put = |f: &Folder, at: &str, text: &str| {
        crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap()
            .keep_at_for_tests(text, text, None, Some(at), None).unwrap();
    };
    // The day a stored time falls on here, wherever the tests run.
    let here = |at: &str| {
        chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M:%S").unwrap().and_utc()
            .with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()
    };
    let (one, two, late) = ("2026-03-01 12:00:00", "2026-03-04 12:00:00", "2026-03-04 23:59:59");
    put(&a, one, "a1");
    put(&a, two, "a2");
    put(&b, two, "b1");
    put(&b, late, "b2");
    put(&b, "2026-01-01 12:00:00", "before it all");
    put(&old, "2025-01-01 12:00:00", "o1");
    let mut remembered = Remembered::default();
    let mut seen = DaysSeen::default();
    let since = "2026-02-01 00:00:00";
    let (days, unread) = kept_by_day(&last_written(&reg, &mut remembered), since, &mut seen);
    // Kept after a time, not at it; and nothing for a folder that is only older.
    let written = last_written(&reg, &mut remembered);
    assert_eq!([since, one, two, late].map(|at| kept_after(&written, at)), [4, 3, 1, 0]);
    let mut want: BTreeMap<String, i64> = BTreeMap::new();
    for at in [one, two, two, late] {
        *want.entry(here(at)).or_insert(0) += 1;
    }
    assert_eq!((days, unread), (want.clone(), 0), "nothing from before `since`");

    // One more in a folder already read, older than its newest: its count tells.
    put(&a, one, "a3");
    *want.get_mut(&here(one)).unwrap() += 1;
    let written = last_written(&reg, &mut remembered);
    assert_eq!(kept_by_day(&written, since, &mut seen).0, want);

    // Asked again with nothing changed, no file is needed: they could be gone.
    std::fs::rename(&a.db_path, a.db_path.with_extension("aside")).unwrap();
    assert_eq!(kept_by_day(&written, since, &mut seen), (want.clone(), 0));
    // Another span reads them afresh, and says which it couldn't.
    let (days, unread) = kept_by_day(&written, "2026-02-02 00:00:00", &mut seen);
    assert_eq!(unread, 1);
    assert_eq!(days.values().sum::<i64>(), 2, "Beta's two");
}

/// Several folders searched together are one search: what one holds, another's like of it
/// is not taken for.
#[test]
fn a_word_one_folder_holds_as_typed_is_not_taken_for_its_like_in_another() {
    struct Even;
    impl EmbeddingBackend for Even {
        fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
            let mut v = vec![0.0; 384];
            if text.starts_with("? ") { v[0] = 1.0 } else { (v[0], v[1]) = (0.2, 0.96f32.sqrt()) }
            Ok(v)
        }
        fn name(&self) -> &str { "even" }
    }
    let (_tmp, reg) = setup();
    let keep = |folder: &str, text: &str| {
        let f = reg.scan().folders.into_iter().find(|f| f.name == folder).unwrap_or_else(|| reg.create(folder, "", None).unwrap());
        crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap().keep_with_backend(text, text, None, Some(&Even)).unwrap();
    };
    keep("Farm", "the horse needs new shoes");
    keep("Farm", "ein schöner Abend war schön");
    let meaning = |q: &str| -> Vec<(String, f32)> {
        search_across(&reg, &Search::Semantic(&format!("? {q}"), Some(&Even)), &Window::all(), 9).hits.into_iter().map(|h| (h.entry.gist, h.entry.score.unwrap())).collect()
    };
    let words = |q: &str| -> Vec<String> { search_across(&reg, &Search::Keyword(q), &Window::all(), 9).hits.into_iter().map(|h| h.entry.gist).collect() };
    let about = |x: f32, y: f32| (x - y).abs() < 1e-4;
    // Alone, the one with other accents is what was meant: no folder holds it as typed.
    assert!(meaning("house").iter().all(|f| about(f.1, 0.2)), "a horse is no house");
    assert_eq!(words("schon"), ["ein schöner Abend war schön"]);
    keep("Home", "the inspection of the house is on Monday");
    keep("Home", "schon wieder Regen");
    let found = meaning("house");
    assert!(found[0].0.contains("house") && about(found[0].1, 0.6) && found[1..].iter().all(|f| about(f.1, 0.2)), "{found:?}");
    let found = meaning("schon");
    assert!(found[0].0.contains("schon") && about(found[0].1, 0.6) && about(found[1].1, 0.4), "{found:?}");
    // By words alone nothing is hidden: as typed first, in whichever folder, and however old.
    assert_eq!(words("schon"), ["schon wieder Regen", "ein schöner Abend war schön"]);
    for i in 0..9 { keep("Farm", &format!("schöner Tag {i}")); }
    assert_eq!((words("schon").len(), words("schon")[0].as_str()), (9, "schon wieder Regen"));
}

/// What has been put away can be read by whoever names it. A folder that is there and can't
/// be used is not covered by an archived one of its name, and neither of two is guessed at.
#[test]
fn an_archived_folder_is_found_to_read_and_never_in_place_of_another() {
    let (_tmp, reg) = setup();
    let first = reg.create("Work", "", None).unwrap();
    reg.archive("Work").unwrap();
    assert!(reg.find("Work").is_err());
    for name in ["work", &first.uuid, &first.short_id()] { assert_eq!(reg.find_to_read(name).unwrap().uuid, first.uuid); }
    assert!(reg.find_to_read("Wor").unwrap_err().starts_with("No folder called"));
    // One in use has the name before it.
    let second = reg.create("Work", "", None).unwrap();
    assert_eq!(reg.find_to_read("Work").unwrap().uuid, second.uuid);
    // That one is blocked as a copy: said, and the archived one isn't read in its stead.
    let twin = reg.home.join("twin");
    std::fs::create_dir_all(&twin).unwrap();
    std::fs::copy(&second.db_path, twin.join("memory.db")).unwrap();
    let why = reg.find_to_read("Work").unwrap_err();
    assert!(!why.starts_with("No folder called"), "{why}");
    std::fs::remove_dir_all(&twin).unwrap();
    // Two archived ones of the name: neither.
    reg.archive("Work").unwrap();
    assert!(reg.find_to_read("Work").is_err() && reg.find_to_read(&second.short_id()).is_ok());
}
