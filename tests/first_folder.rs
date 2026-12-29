//! The first folder from 5.3.1, run as a person runs the program: a data directory as
//! Geniuz 5.3.0 left it, with "My memory" at the root, and a fresh one made by 5.3.1,
//! which has no first folder.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The program, with a data directory of its own and nothing of the person's: no
/// GENIUZ_DB, no search helper, no embedding service. The data directory's `models` is a
/// file, so the search model is neither loaded nor fetched; memories are kept unembedded.
fn command(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_geniuz"));
    c.args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("first-folder-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_MODELS_PATH")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(home);
    c
}

fn geniuz(home: &Path, args: &[&str]) -> Output {
    command(home, args).output().unwrap()
}

/// `folder move-first` as if no other Geniuz program were running. The tests in this
/// file run the program several at a time, and the computer that runs them may have
/// Geniuz running too: on Windows, where the command refuses while any other runs, that
/// would decide these tests. The variable is read only by a build made for testing
/// (`debug_assertions`), never by a release. The refusal itself is tested in the
/// library, with the list given (`other_geniuz_programs_stop_the_move_only_where_there_is_no_link`).
fn alone(home: &Path, args: &[&str]) -> Output {
    command(home, args).env("GENIUZ_TEST_NO_OTHER_PROGRAMS", "1").output().unwrap()
}

fn text(out: &Output) -> (String, String) {
    (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// A data directory with nothing in it but `models` (a file, see `command`).
fn fresh() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    (t, home)
}

/// A data directory as Geniuz 5.3.0 left it: "My memory" at the root, as `memory.db`,
/// holding one memory, beside another folder. Made with the program, then the first
/// folder's file put where 5.3.0 kept it. Returns the memory's address.
fn as_530_left_it(home: &Path) -> String {
    for args in [
        &["folder", "create", "My memory"][..],
        &["keep", "-f", "My memory", "-c", "The harbor survey is due in March.", "-g", "plan: harbor survey"],
        &["folder", "create", "Work"],
    ] {
        let out = geniuz(home, args);
        assert!(out.status.success(), "{:?}: {}", args, text(&out).1);
    }
    put_my_memory_at_root(home);
    let conn = rusqlite::Connection::open(home.join("memory.db")).unwrap();
    let folder: String = conn.query_row("SELECT value FROM _meta WHERE key = 'folder_uuid'", [], |r| r.get(0)).unwrap();
    let memory: String = conn.query_row("SELECT memory_uuid FROM memories", [], |r| r.get(0)).unwrap();
    format!("{}:{}", &folder[..8].to_uppercase(), &memory[..8].to_uppercase())
}

/// Put the folder called "My memory", made with the program, where 5.3.0 kept its first
/// folder: its file at the root, and its directory gone.
fn put_my_memory_at_root(home: &Path) {
    let dir = std::fs::read_dir(home)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            if !p.join("memory.db").is_file() {
                return false;
            }
            let conn = rusqlite::Connection::open(p.join("memory.db"));
            conn.is_ok_and(|c| {
                c.query_row("SELECT value FROM _meta WHERE key = 'folder_name'", [], |r| r.get::<_, String>(0))
                    .is_ok_and(|n| n == "My memory")
            })
        })
        .expect("My memory was made");
    for end in ["", "-wal", "-shm"] {
        let from = dir.join(format!("memory.db{end}"));
        if from.exists() {
            std::fs::rename(&from, home.join(format!("memory.db{end}"))).unwrap();
        }
    }
    std::fs::remove_dir(&dir).unwrap();
}

/// 5.3.1 leaves "My memory" where 5.3.0 left it: a scan, a list, a read that names no
/// folder, a keep and an address all use the root file, and nothing is made beside it,
/// no note, no link, no directory of its own. (Why it is never moved: src/folders/first.rs.)
#[test]
fn a_data_directory_from_5_3_0_keeps_its_first_folder_where_it_is() {
    let (_t, home) = fresh();
    let address = as_530_left_it(&home);
    let id_short = address.split(':').next().unwrap().to_string();
    let root = home.join("memory.db");
    let listing = |home: &Path| -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(home).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    };
    let before = listing(&home);

    let out = geniuz(&home, &["folder", "list"]);
    let (list, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert!(list.contains(&format!("{id_short} | My memory | 1 memory")), "{list}");

    // Named, it is read, and only it. Named by nobody, it is one folder among the others.
    let out = geniuz(&home, &["recall", "-f", "My memory"]);
    let (recall, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert!(recall.contains("plan: harbor survey") && recall.contains("read 1 folder of 2: My memory"), "{recall}");
    assert_eq!(geniuz(&home, &["recall"]).status.code(), Some(3));
    let out = geniuz(&home, &["status", "-f", "My memory", "--json"]);
    let status: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(std::fs::canonicalize(status["folder"]["path"].as_str().unwrap_or_default()).ok(), std::fs::canonicalize(&root).ok(), "{status}");

    // An address opens the same memory.
    let out = geniuz(&home, &["recall", &address]);
    let (opened, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert!(opened.contains("The harbor survey is due in March."), "{opened}");

    // Keeping by name goes to it, at the root.
    let out = geniuz(&home, &["keep", "-f", "My memory", "-c", "Survey moved to April.", "-g", "plan: survey date"]);
    assert!(out.status.success(), "{}", text(&out).1);
    assert!(text(&out).0.contains(&id_short), "{}", text(&out).0);
    let conn = rusqlite::Connection::open(&root).unwrap();
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2);
    drop(conn);

    assert!(std::fs::symlink_metadata(&root).unwrap().is_file(), "a plain file, where it was");
    let mut after = listing(&home);
    after.retain(|n| !before.contains(n) && !["memory.db-wal", "memory.db-shm", "registry.lock", "run"].contains(&n.as_str()));
    assert!(after.is_empty(), "made beside it: {after:?}");
    assert!(!home.join("first-folder").exists());
}

/// `folder list` says, only where the first folder is still at the root, that it is, and
/// names the command; `folder move-first` backs it up and moves it, says so in words or
/// as data, and run again says there is nothing more to do. Reads that name no folder,
/// addresses and keeps by name all reach it where it went.
#[test]
fn folder_move_first_moves_my_memory_when_a_person_asks() {
    let (_t, home) = fresh();
    let address = as_530_left_it(&home);
    let id_short = address.split(':').next().unwrap().to_string();
    let root = home.join("memory.db");

    let (list, _) = text(&geniuz(&home, &["folder", "list"]));
    assert!(list.contains("My memory, your first folder, is still at the root") && list.contains("`geniuz folder move-first`"), "{list}");
    let out = geniuz(&home, &["folder", "list", "--json"]);
    let listed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(listed["at_root"]["what"], "first_folder", "{listed}");
    assert_eq!(listed["at_root"]["command"], "geniuz folder move-first");
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file(), "a list moved nothing");

    let out = alone(&home, &["folder", "move-first"]);
    let (said, err) = text(&out);
    assert!(out.status.success(), "{said}{err}");
    assert!(said.starts_with(&format!("Moved My memory ({id_short}) from ")), "{said}");
    assert!(said.contains("A backup, checked by SQLite and holding the same 1 memory, is at ") && said.contains("never removed"), "{said}");
    let id = std::fs::read_to_string(home.join("first-folder")).unwrap().trim().to_string();
    let moved = home.join(&id).join("memory.db");
    assert!(moved.is_file());
    let backups: Vec<_> = std::fs::read_dir(home.join("backups")).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(backups.len(), 1);
    assert!(said.contains(&*backups[0].display().to_string()), "{said}");
    #[cfg(unix)]
    assert_eq!(std::fs::read_link(&root).unwrap(), Path::new(&id).join("memory.db"), "a link for older versions");
    #[cfg(not(unix))]
    assert!(!root.exists());

    // No line in the list now, and none in its data.
    let (list, _) = text(&geniuz(&home, &["folder", "list"]));
    assert!(!list.contains("move-first") && list.contains(&format!("{id_short} | My memory | 1 memory")), "{list}");
    let out = geniuz(&home, &["folder", "list", "--json"]);
    let listed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(listed.get("at_root").is_none(), "{listed}");

    // As before the move: a read that names no folder, an address, a keep by name.
    let (recall, _) = text(&geniuz(&home, &["recall", "-f", "My memory"]));
    assert!(recall.contains("plan: harbor survey") && recall.contains("read 1 folder of 2: My memory"), "{recall}");
    let (opened, _) = text(&geniuz(&home, &["recall", &address]));
    assert!(opened.contains("The harbor survey is due in March."), "{opened}");
    let out = geniuz(&home, &["keep", "-f", "My memory", "-c", "Survey moved to April.", "-g", "plan: survey date"]);
    assert!(out.status.success() && text(&out).0.contains(&id_short), "{:?}", text(&out));

    // Run again: nothing to do, said, exit 0, nothing changed.
    let out = alone(&home, &["folder", "move-first", "--json"]);
    assert!(out.status.success(), "{:?}", text(&out));
    let again: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(again["ok"], true);
    assert_eq!(again["outcome"], "already_moved");
    assert_eq!(again["uuid"], id.as_str());
    assert_eq!(std::fs::read_dir(home.join("backups")).unwrap().count(), 1, "no second backup");
    let (said, _) = text(&alone(&home, &["folder", "move-first"]));
    assert!(said.starts_with("Your first folder") && said.contains("already has a directory of its own"), "{said}");
}

/// `folder move-first --json` on a data directory with the first folder at the root: the
/// same as data. With none, it says there is nothing to move. Refused, it exits 1, with
/// the reason in the data and a line on stderr.
#[test]
fn folder_move_first_answers_as_data() {
    let (_t, home) = fresh();
    let out = alone(&home, &["folder", "move-first", "--json"]);
    assert!(out.status.success());
    let none: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(none["outcome"], "nothing_to_move");
    assert!(!home.join("backups").exists());

    as_530_left_it(&home);
    // Where the backups go is taken: refused, and nothing moves.
    std::fs::write(home.join("backups"), "someone's").unwrap();
    let out = alone(&home, &["folder", "move-first", "--json"]);
    assert!(!out.status.success());
    let refused: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["outcome"], "refused");
    assert!(refused["reason"].as_str().unwrap().contains("backup couldn't be made"), "{refused}");
    assert!(text(&out).1.contains("Nothing was moved"), "{:?}", text(&out));
    assert!(std::fs::symlink_metadata(home.join("memory.db")).unwrap().is_file());
    std::fs::remove_file(home.join("backups")).unwrap();

    let out = alone(&home, &["folder", "move-first", "--json"]);
    assert!(out.status.success(), "{:?}", text(&out));
    let done: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(done["ok"], true);
    assert_eq!(done["outcome"], "moved");
    assert_eq!(done["memories"], 1);
    assert_eq!(done["name"], "My memory");
    assert!(std::path::Path::new(done["backup"].as_str().unwrap()).is_file());
    assert!(std::path::Path::new(done["to"].as_str().unwrap()).is_file());
    assert!(done["other_programs"].is_array() || done["other_programs_unknown"].is_string(), "{done}");
}

/// `folder move-first --check` says what a move by itself would do and changes nothing:
/// the Mac menu runs it once a minute, so a check that moved would move behind the
/// person's back. Its JSON is what the menu reads. (On Windows the installer makes the
/// move, and the check answers that.)
#[cfg(unix)]
#[test]
fn folder_move_first_check_only_says() {
    let (_t, home) = fresh();
    let out = alone(&home, &["folder", "move-first", "--check", "--json"]);
    assert!(out.status.success(), "{:?}", text(&out));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v, serde_json::json!({ "state": "nothing" }));

    as_530_left_it(&home);
    let listing = |h: &Path| { let mut n: Vec<_> = std::fs::read_dir(h).unwrap().flatten().map(|e| e.file_name()).collect(); n.sort(); n };
    let before = listing(&home);
    for _ in 0..2 {
        let out = alone(&home, &["folder", "move-first", "--check", "--json"]);
        assert!(out.status.success(), "{:?}", text(&out));
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v, serde_json::json!({ "state": "ready" }));
    }
    assert!(std::fs::symlink_metadata(home.join("memory.db")).unwrap().is_file(), "still at the root");
    assert!(!home.join("backups").exists(), "no backup made");
    assert_eq!(listing(&home), before, "nothing added or taken away");
    let (said, _) = text(&alone(&home, &["folder", "move-first", "--check"]));
    assert!(said.contains("moves the next time a Geniuz starts"), "{said}");
}

/// While two folders are called "My memory", `folder list` says so, in words and as data,
/// whatever is at the root: the first folder, one an older Geniuz made again, or nothing.
/// What it says of a folder made again is what the command will do with that one.
#[test]
fn folder_list_tells_a_clash_of_the_first_folders_name_whatever_is_at_the_root() {
    let (t, home) = fresh();
    as_530_left_it(&home);
    let list = || {
        let out = geniuz(&home, &["folder", "list", "--json"]);
        (text(&geniuz(&home, &["folder", "list"])).0, serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap())
    };
    let clash = "More than one folder is called My memory, so a keep or a read that names it is refused.";
    let file_of = |name: &str| {
        let (_, data) = list();
        let found = data["folders"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("{name}: {data}")).clone();
        home.join(found["uuid"].as_str().unwrap().to_uppercase()).join("memory.db")
    };
    // A name is read from the folder's file, where anything may have changed it.
    let call = |db: &Path, name: &str| {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute("UPDATE _meta SET value = ?1 WHERE key = 'folder_name'", [name]).unwrap();
    };
    let work = file_of("Work");

    // The first folder at the root, and no clash; then one.
    let (said, data) = list();
    assert!(!said.contains(clash) && data.get("name_clash").is_none(), "{said}{data}");
    call(&work, "My memory");
    let (said, data) = list();
    assert!(said.contains(clash) && said.contains("is still at the root"), "{said}");
    assert!(data["name_clash"]["message"].as_str().unwrap().starts_with(clash), "{data}");
    assert!(!geniuz(&home, &["keep", "-f", "My memory", "-c", "x", "-g", "x"]).status.success(), "refused, as it says");

    // Moved, the answer tells it, and so does the list with nothing at the root.
    let out = alone(&home, &["folder", "move-first", "--json"]);
    let done: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((&done["outcome"], &done["shares_its_name"], &done["made_by_an_older_geniuz"]), (&"moved".into(), &true.into(), &false.into()), "{done}");
    assert!(done["message"].as_str().unwrap().contains(clash), "{done}");
    let (said, data) = list();
    assert!(said.contains(clash) && data.get("at_root").is_none() && data.get("name_clash").is_some(), "{said}{data}");

    // A folder an older Geniuz made again: no link at the root, and a file there.
    for name in ["memory.db", "memory.db-wal", "memory.db-shm", "memory.db-journal"] {
        if std::fs::symlink_metadata(home.join(name)).is_ok() {
            std::fs::rename(home.join(name), t.path().join(name)).unwrap();
        }
    }
    assert!(geniuz(&home, &["folder", "create", "Again"]).status.success());
    let again = file_of("Again");
    call(&again, "Again");
    std::fs::rename(&again, home.join("memory.db")).unwrap();
    // Not called My memory itself: the two that are clash, and it keeps its name.
    let (said, data) = list();
    assert_eq!(data["at_root"]["what"], "made_by_an_older_geniuz", "{data}");
    assert!(said.contains(clash) && said.contains("gives it a directory of its own.") && !said.contains("a name of its own"), "{said}");
    // Called My memory, it is given a name; and the first having it too is still told.
    call(&home.join("memory.db"), "My memory");
    call(&work, "Work");
    let (said, _) = list();
    assert!(said.contains(clash) && said.contains("gives it a directory and a name of its own."), "{said}");
    let out = alone(&home, &["folder", "move-first", "--json"]);
    let done: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((&done["outcome"], &done["shares_its_name"], &done["made_by_an_older_geniuz"]), (&"moved".into(), &false.into(), &true.into()), "{done}");
    let (said, data) = list();
    assert!(!said.contains(clash) && data.get("name_clash").is_none() && data.get("at_root").is_none(), "{said}{data}");
}

/// A copy of the first folder's file put in the data directory by hand blocks the folder,
/// for being in two places. That is no clash of names: neither the move nor the list says
/// it is, and no rename, which would be refused, is offered.
#[test]
fn a_copy_of_the_first_folder_is_not_told_as_a_clash_of_names() {
    let (_t, home) = fresh();
    as_530_left_it(&home);
    std::fs::create_dir(home.join("my-copy")).unwrap();
    std::fs::copy(home.join("memory.db"), home.join("my-copy").join("memory.db")).unwrap();
    let out = alone(&home, &["folder", "move-first", "--json"]);
    let done: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((&done["outcome"], &done["shares_its_name"]), (&"moved".into(), &false.into()), "{done}");
    assert!(!done["message"].as_str().unwrap().contains("folder rename"), "{done}");
    let (said, _) = text(&geniuz(&home, &["folder", "list"]));
    assert!(said.contains("! Blocked: My memory") && !said.contains("More than one folder is called"), "{said}");
}

/// Two other folders share the name "My memory", and the one that moves has another: the
/// answer is about the one that moved, and the list tells the clash of the others.
#[test]
fn a_clash_between_other_folders_is_not_told_of_the_one_that_moved() {
    let (_t, home) = fresh();
    as_530_left_it(&home);
    let out = geniuz(&home, &["folder", "create", "Second"]);
    assert!(out.status.success(), "{:?}", text(&out));
    let call = |db: &Path, name: &str| {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute("UPDATE _meta SET value = ?1 WHERE key = 'folder_name'", [name]).unwrap();
    };
    for dir in std::fs::read_dir(&home).unwrap().flatten().map(|e| e.path()).filter(|p| p.join("memory.db").is_file()) {
        call(&dir.join("memory.db"), "My memory");
    }
    call(&home.join("memory.db"), "Journal");
    let out = alone(&home, &["folder", "move-first", "--json"]);
    let done: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((&done["outcome"], &done["name"], &done["shares_its_name"]), (&"moved".into(), &"Journal".into(), &false.into()), "{done}");
    let (said, _) = text(&geniuz(&home, &["folder", "list"]));
    assert!(said.contains("More than one folder is called My memory"), "{said}");
}

/// The first folder still at the root is named as it is called now, not as it was made.
#[test]
fn a_renamed_first_folder_at_the_root_is_named_as_it_is() {
    let (_t, home) = fresh();
    as_530_left_it(&home);
    assert!(geniuz(&home, &["folder", "rename", "My memory", "Journal"]).status.success());
    let (said, _) = text(&geniuz(&home, &["folder", "list"]));
    assert!(said.contains("Journal, your first folder, is still at the root") && !said.contains("My memory"), "{said}");
}

/// A fresh data directory has no first folder. `recall` and `recent` say there are none
/// yet, and read the only one there is; every other command that reads one folder is refused in
/// its own terms: --all is offered only where the command takes it, and where there are
/// no folders at all, the way to make one.
#[test]
fn on_a_fresh_data_directory_a_read_that_names_no_folder_is_answered_in_its_own_terms() {
    let (_t, home) = fresh();
    assert!(!home.join("memory.db").exists());

    for args in [&["recall"][..], &["recent"], &["recall", "harbor"]] {
        let out = geniuz(&home, args);
        let (said, err) = text(&out);
        assert!(out.status.success(), "{args:?}: {err}");
        assert!(said.contains("searched: 0 folders"), "{args:?}: {said}");
        assert!(said.contains("There are no folders yet") && said.contains("geniuz folders --create"), "{args:?}: {said}");
    }
    let out = geniuz(&home, &["folder", "list"]);
    assert!(text(&out).0.contains("No folders yet. Make one with: geniuz folders --create NAME"), "{:?}", text(&out));

    let refused = |args: &[&str]| -> String {
        let out = geniuz(&home, args);
        assert!(!out.status.success(), "{args:?}: {:?}", text(&out));
        text(&out).1
    };
    for args in [&["status"][..], &["image"], &["folder", "show"], &["recall", "--random"], &["backfill"], &["folder", "check"]] {
        let err = refused(args);
        assert!(err.contains("There are no folders yet") && err.contains("geniuz folders --create"), "{args:?}: {err}");
        assert!(!err.contains("--all"), "{args:?}: {err}");
    }
    let err = refused(&["keep", "-c", "x", "-g", "x"]);
    assert!(err.contains("geniuz folders --create"), "{err}");

    // With one folder, that is the one, for every command that uses one.
    assert!(geniuz(&home, &["folder", "create", "Work"]).status.success());
    for args in [&["status"][..], &["folder", "show"], &["folder", "check"]] {
        let out = geniuz(&home, args);
        assert!(out.status.success() && text(&out).0.contains("Work"), "{args:?}: {:?}", text(&out));
    }
    assert!(!text(&geniuz(&home, &["backfill"])).1.contains("No folder was named"));
    let out = geniuz(&home, &["recall"]);
    assert!(out.status.success() && text(&out).0.contains("read 1 folder of 1: Work"), "{:?}", text(&out));
    for args in [&["recall", "--random"][..], &["image"]] { assert!(geniuz(&home, args).status.success(), "the only folder, for this too: {args:?}"); }
}

/// The MCP server on a fresh data directory: `recall {}`, the call that starts a
/// conversation, finds none; the folders tool says there are none rather than
/// answering with nothing; a call that needs one folder is refused in the server's own
/// terms, never in command-line flags.
#[test]
fn over_mcp_a_fresh_data_directory_answers_in_the_tools_terms() {
    let (_t, home) = fresh();
    let calls = [
        ("recall", serde_json::json!({})),
        ("folders", serde_json::json!({})),
        ("recall", serde_json::json!({ "thread": "13625F6B" })),
        ("keep", serde_json::json!({ "content": "x", "gist": "x" })),
    ];
    let answers = mcp(&home, &calls);
    let (recall, is_err) = &answers[0];
    assert!(!is_err && recall.contains("searched: 0 folders"), "{recall}");
    assert!(recall.contains("There are no folders yet") && recall.contains("folders tool"), "{recall}");
    let (folders, is_err) = &answers[1];
    assert!(!is_err && folders.contains("There are no folders yet"), "{folders}");
    for (said, is_err) in &answers[2..] {
        assert!(is_err, "{said}");
        assert!(said.contains("There are no folders yet") && said.contains("folders tool"), "{said}");
        for flag in ["-f", "--all", "geniuz folder"] {
            assert!(!said.contains(flag), "{flag} in {said}");
        }
    }
    // The description of folder is true on a fresh data directory too.
    let tools = mcp_tools(&home);
    assert!(!tools.contains("else My memory."), "{tools}");
}

/// The server, as a client starts it, given `calls` in order; each answer's text and
/// whether it is an error.
fn mcp(home: &Path, calls: &[(&str, serde_json::Value)]) -> Vec<(String, bool)> {
    let mut lines = vec![
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_string(),
    ];
    for (i, (name, args)) in calls.iter().enumerate() {
        lines.push(serde_json::json!({ "jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string());
    }
    let replies = serve(home, &lines);
    (1..=calls.len())
        .map(|id| {
            let r = replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no answer {id}: {replies:?}"));
            (r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string(), r["result"]["isError"] == true)
        })
        .collect()
}

fn mcp_tools(home: &Path) -> String {
    let lines = [
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#.to_string(),
    ];
    serve(home, &lines).iter().find(|r| r["id"] == 1).map(|r| r.to_string()).unwrap_or_default()
}

fn serve(home: &Path, lines: &[String]) -> Vec<serde_json::Value> {
    let mut server = command(home, &["mcp", "serve"])
        .env("GENIUZ_MODELS_PATH", home.join("models").join("none"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = server.stdin.take().unwrap();
    for line in lines {
        writeln!(stdin, "{}", line).unwrap();
    }
    drop(stdin);
    let out = server.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("Couldn't open your folder"), "no folder to read by default is nothing to report: {stderr}");
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// `recent --json` names itself `recent` whether it read a folder or listed them: a script
/// sees one name.
#[test]
fn recent_json_is_recent_with_or_without_a_first_folder() {
    let (_t, home) = fresh();
    assert!(geniuz(&home, &["folder", "create", "Work"]).status.success());
    let action = |home: &Path, args: &[&str]| -> String {
        let out = geniuz(home, args);
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.success(), v["ok"] == true, "{:?}", text(&out));
        v["action"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(action(&home, &["recent", "--json"]), "recent");
    assert_eq!(action(&home, &["recent", "--json", "-f", "Work"]), "recent");
    let (_t, upgraded) = fresh();
    as_530_left_it(&upgraded);
    assert_eq!(action(&upgraded, &["recent", "--json"]), "recent");
}

/// Nobody chose a folder and there are several: nothing is read, whatever was asked for, and
/// they are listed, "My memory" among them. (Up to 5.4.3 every folder was read, or My memory.)
#[test]
fn with_several_folders_and_none_chosen_nothing_is_read_and_they_are_listed() {
    for with_a_first_folder in [false, true] {
        let (_t, home) = fresh();
        for args in [
            &["folder", "create", "My memory"][..],
            &["keep", "-f", "My memory", "-c", "Survey in March.", "-g", "plan: survey"],
            &["folder", "create", "Work", "-d", "Decisions on the \"shop\""],
            &["keep", "-f", "Work", "-c", "Invoices go out weekly.", "-g", "decision: weekly invoices"],
        ] {
            assert!(geniuz(&home, args).status.success(), "{args:?}");
        }
        if with_a_first_folder { put_my_memory_at_root(&home); }
        for args in [
            &["recall"][..], &["recent"], &["recall", "invoices"], &["recall", "--grep", "invoices"], &["recall", "--count"],
            &["recall", "--grep", "Invoices", "--count"], &["recall", "--random"], &["recall", "--thread", "13625F6B"], &["recall", "--full", "-l", "5"],
            &["watch", "--once", "--since", "13625F6B"], &["image"], &["image", "6BCDC189"],
        ] {
            let out = geniuz(&home, args);
            let (said, err) = text(&out);
            assert_eq!((out.status.code(), said.as_str()), (Some(3), ""), "{args:?}: {err}");
            assert!(err.starts_with(if args.iter().any(|a| a.eq_ignore_ascii_case("invoices")) { "Nothing was searched yet. You have 2 folders: which one would you like to search?\n" } else { "Nothing was read yet. You have 2 folders: which one would you like to read?\n" }), "{args:?}: {err}");
            assert!(err.contains("My memory    1 memory, last ") && err.contains("Decisions on the \"shop\""), "{args:?}: {err}");
            for kept in ["weekly", "survey", "Survey"] { assert!(!err.contains(kept), "{args:?}: {err}"); }
            // The command as it was typed, with the folder in it, runs.
            let line = err.lines().find(|l| l.trim_start().starts_with(&format!("geniuz {} --folder ", args[0]))).unwrap_or_else(|| panic!("{err}"));
            assert!(line.ends_with(&args[1..].join(" ")), "{args:?}: {line}");
            let all = err.contains("geniuz recall --all");
            assert_eq!(all, args[0] == "recall" && !args.contains(&"--random") && !args.contains(&"--thread"), "{args:?}: {err}");
        }
        // An image's address names its folder.
        let list: serde_json::Value = serde_json::from_slice(&geniuz(&home, &["folder", "list", "--json"]).stdout).unwrap();
        let work = list["folders"].as_array().unwrap().iter().find(|f| f["name"] == "Work").unwrap()["id"].as_str().unwrap().to_string();
        let out = geniuz(&home, &["image", &format!("{work}:6BCDC189")]);
        assert!(out.status.code() == Some(1) && text(&out).1.contains("No image") && !text(&out).1.contains("Which one"), "{:?}", text(&out));
        // Words with a space are quoted; what no one quoting makes safe is left out.
        let (_, err) = text(&geniuz(&home, &["recall", "weekly invoices"]));
        assert!(err.contains(" \"weekly invoices\"\n"), "{err}");
        // What a shell would act on stands in quotes it leaves alone, or is said to be missing.
        for odd in ["it costs $5", "wow!", "=foo", "a $(b) `c`", "it's $5", "two\nlines"] {
            let (_, err) = text(&geniuz(&home, &["recall", odd]));
            let said = if odd == "=foo" { "\"=foo\"".to_string() } else if cfg!(unix) && !odd.contains(['\'', '\n']) { format!("'{odd}'") } else { "\"<the words you typed>\"".to_string() };
            assert_eq!(err.matches(&said).count(), 2, "{odd}: {err}");
        }

        // For a script: a state of its own, and no folder where a memory would be.
        for args in [&["image", "--json"][..], &["watch", "--once", "--since", "13625F6B", "--json"]] {
            let v: serde_json::Value = serde_json::from_slice(&geniuz(&home, args).stdout).unwrap();
            assert_eq!((v["state"].as_str(), v["action"].as_str()), (Some("no_folder_named"), Some(args[0])), "{v}");
            assert!(args[0] != "watch" || text(&geniuz(&home, args)).0.lines().count() == 1, "one line each, as its memories");
            // Named, what a script reads is only what it was.
            let named = geniuz(&home, &[args, &["-f", "Work"]].concat());
            assert!(named.status.success() == (args[0] == "image") && !text(&named).0.contains("read 1 folder"), "{:?}", text(&named));
        }
        let out = geniuz(&home, &["recall", "invoices", "--json"]);
        assert_eq!(out.status.code(), Some(3));
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!((&v["ok"], &v["state"], &v["folder_count"]), (&false.into(), &"no_folder_named".into(), &2.into()), "{v}");
        assert!(v.get("memories").is_none() && v.get("count").is_none(), "{v}");
        assert_eq!(v["choose_from"].as_array().unwrap().len(), 2);

        let answers = mcp(&home, &[
            ("recall", serde_json::json!({})), ("recall", serde_json::json!({ "query": "invoices" })), ("recall", serde_json::json!({ "grep": "invoices" })),
            ("recall", serde_json::json!({ "query": "", "folder": " " })), ("recall", serde_json::json!({ "thread": "13625F6B" })), ("recall_recent", serde_json::json!({})),
        ]);
        for (n, (said, is_err)) in answers.iter().enumerate() {
            let (done, does) = if [1, 2].contains(&n) { ("searched", "searches") } else { ("read", "reads") };
            assert!(is_err, "{n}: {said}");
            assert!(said.starts_with(&format!("Error: no folder was named, so nothing was {done} yet.\nThe same recall with folder set to one of the names below {does} that one.")), "{n}: {said}");
            assert!(said.contains("\n- Work | 1 memory, last ") && said.contains(" | \"Decisions on the 'shop'\""), "{n}: {said}");
            for no in ["weekly", "urvey", "-f ", "--folder", "--all", "geniuz "] { assert!(!said.contains(no), "{n}: {no}: {said}"); }
        }
        // One and all together: more could be read than was meant.
        let both = mcp(&home, &[("recall", serde_json::json!({ "folder": "Work", "all": true })), ("recall", serde_json::json!({ "image": "6BCDC189" }))]);
        assert!(both[0].1 && both[0].0.contains("so nothing was read") && !both[0].0.contains("weekly"), "{}", both[0].0);
        assert!(both[1].1 && both[1].0.starts_with("Error: no folder was named") && !both[1].0.contains("all: true"), "an image too: {}", both[1].0);
        assert!(mcp(&home, &[("recall", serde_json::json!({ "folder": ["Work"], "all": true }))])[0].1);
        let count = geniuz(&home, &["recall", "-f", "Work", "--count"]);
        assert!(text(&count).0 == "1\n" && text(&count).1.contains("read 1 folder of 2: Work\nsearched: "), "{:?}", text(&count));
        // Named, or all asked for, they are read as ever, and the answer says which.
        let answers = mcp(&home, &[("recall", serde_json::json!({ "folder": "Work" })), ("recall", serde_json::json!({ "all": true }))]);
        assert!(!answers[0].1 && answers[0].0.contains("weekly invoices") && answers[0].0.contains("\nread 1 folder of 2: Work\nsearched: "), "{}", answers[0].0);
        assert!(answers[1].0.contains("weekly invoices") && answers[1].0.contains("plan: survey"), "{}", answers[1].0);
        assert!(text(&geniuz(&home, &["recall", "--all"])).0.contains("searched: 2 folders"));
        let v: serde_json::Value = serde_json::from_slice(&geniuz(&home, &["recall", "-f", "Work", "--json"]).stdout).unwrap();
        assert_eq!((&v["searched"]["folder"]["name"], &v["searched"]["of_folders"]), (&"Work".into(), &2.into()), "{v}");
    }
}

/// A folder that is out of reach still counts: with a drive unplugged, the folder that is
/// left is not shown to somebody who chose none. What is missing is named.
#[test]
fn what_is_shown_does_not_depend_on_whether_a_drive_is_plugged_in() {
    let (t, home) = fresh();
    let away = t.path().join("away");
    std::fs::create_dir_all(&away).unwrap();
    for args in [&["folder", "create", "Work"][..], &["keep", "-f", "Work", "-c", "x", "-g", "kept here"], &["folder", "create", "Far", "--at", away.to_str().unwrap()]] {
        let out = geniuz(&home, args);
        assert!(out.status.success(), "{args:?}: {:?}", text(&out));
    }
    assert_eq!(geniuz(&home, &["recall"]).status.code(), Some(3));
    std::fs::rename(&away, t.path().join("unplugged")).unwrap();
    let out = geniuz(&home, &["recall"]);
    let (said, err) = text(&out);
    assert!(out.status.code() == Some(3) && said.is_empty() && !err.contains("kept here"), "{said}{err}");
    assert!(err.contains("You have one folder that can be read now: would you like to read it?") && err.contains("\n  Left out: ") && err.contains("away") && err.matches("can't be").count() == 1, "{err}");
    let v: serde_json::Value = serde_json::from_slice(&geniuz(&home, &["recall", "--json"]).stdout).unwrap();
    assert_eq!((v["state"].as_str(), v["folders_not_searched"].as_array().map(Vec::len)), (Some("no_folder_named"), Some(1)), "{v}");
    let (said, is_err) = &mcp(&home, &[("recall", serde_json::json!({ "query": "kept" }))])[0];
    assert!(*is_err && !said.contains("kept here") && said.contains("\n- Work | ") && said.contains("\nLeft out: ") && said.contains("\nThis recall asked: {\"query\":\"kept\"}"), "{said}");
}

/// Two folders of one name, in any capitals or accents, are told apart by their IDs.
#[test]
fn folders_of_one_name_are_listed_by_their_ids() {
    let (_t, home) = fresh();
    for name in ["Bar", "Café"] { assert!(geniuz(&home, &["folder", "create", name, "-d", "one\ntwo"]).status.success()); }
    let ids: Vec<String> = std::fs::read_dir(&home).unwrap().flatten().filter(|e| e.path().join("memory.db").exists()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    for id in &ids {
        let conn = rusqlite::Connection::open(home.join(id).join("memory.db")).unwrap();
        conn.execute("UPDATE _meta SET value = 'CAFÉ' WHERE value = 'Bar'", []).unwrap();
    }
    let (_, err) = text(&geniuz(&home, &["recall"]));
    let (said, _) = &mcp(&home, &[("recall", serde_json::json!({}))])[0];
    for id in &ids { assert!(err.contains(&id[..8]) && said.contains(&id[..8]), "{err}\n{said}"); }
    assert!(err.contains("one two") && said.contains("\"one two\""), "{err}\n{said}");
}

/// Ten are listed, the last used first, and the rest are counted. One of two folders with
/// the same name is told by its ID.
#[test]
fn a_long_list_is_cut_and_says_how_many_more() {
    let (_t, home) = fresh();
    for n in 0..13 { assert!(geniuz(&home, &["folder", "create", &format!("Folder {n}")]).status.success()); }
    assert!(geniuz(&home, &["keep", "-f", "Folder 7", "-c", "x", "-g", "x"]).status.success());
    let (_, err) = text(&geniuz(&home, &["recall"]));
    assert!(err.contains("yet. You have 13 folders: ") && err.contains("\n  and 3 more\nTo see them all: geniuz folders\nTo find one: geniuz folders WORD\n"), "{err}");
    assert!(err.lines().nth(2).unwrap().starts_with("  Folder 7 ") && err.contains("geniuz recall --folder \"Folder 7\"\n"), "{err}");
    let (said, _) = &mcp(&home, &[("recall", serde_json::json!({}))])[0];
    assert_eq!(said.matches("\n- ").count(), 10, "{said}");
    assert!(said.contains("\n...and 3 more, used less recently: the folders tool finds one"), "{said}");
}

/// A root memory.db that is a link whose file is gone (a drive not plugged in) is the
/// first folder that can't be opened, said everywhere as 5.3.0 said it: never taken for
/// there being no first folder, which would hide its memories without a word. The texts
/// below are 5.3.0's, run on 12 Dec 2026 against the released program.
#[cfg(unix)]
#[test]
fn a_root_link_whose_file_is_gone_is_said_as_5_3_0_said_it() {
    let (t, home) = fresh();
    as_530_left_it(&home);
    let gone = t.path().join("unplugged");
    std::fs::create_dir_all(&gone).unwrap();
    for end in ["", "-wal", "-shm"] {
        let from = home.join(format!("memory.db{end}"));
        if from.exists() {
            std::fs::rename(&from, gone.join(format!("memory.db{end}"))).unwrap();
        }
    }
    std::fs::rename(&gone, t.path().join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(&gone.join("memory.db"), home.join("memory.db")).unwrap();
    let cant = format!("Failed to open database: unable to open database file: {}", home.join("memory.db").display());

    for args in [&["recall"][..], &["recent"], &["status"], &["folder", "show"]] {
        let out = geniuz(&home, args);
        assert!(!out.status.success(), "{args:?}: {:?}", text(&out));
        // A recall also lists the folders there are.
        let then = if args[0].starts_with("rec") { "\nNothing was read yet. You have one folder that can be read now: " } else { "" };
        assert!(text(&out).1.trim().starts_with(&format!("{cant}{then}")) && (!then.is_empty() || text(&out).1.trim() == cant), "{args:?}: {:?}", text(&out));
    }
    let (list, _) = text(&geniuz(&home, &["folder", "list"]));
    assert!(list.contains(&format!("? {cant}")) && list.contains("| Work |") && !list.contains("No folders yet"), "{list}");
    let out = geniuz(&home, &["folder", "check", "--all"]);
    assert!(!out.status.success());
    let (report, summary) = text(&out);
    assert!(report.contains(&format!("? Not checked: {}: {cant}", home.display())), "{report}");
    assert_eq!(summary.trim(), "1 folder sound; 1 place not checked.");
    let (all, _) = text(&geniuz(&home, &["recall", "--all"]));
    assert!(all.contains("Not searched:") && all.contains(&cant), "{all}");
    assert!(std::fs::symlink_metadata(home.join("memory.db")).unwrap().file_type().is_symlink(), "left as it is");
}

/// The MCP server, given one message at a time.
#[cfg(unix)]
struct Server {
    child: std::process::Child,
    to: std::process::ChildStdin,
    from: std::io::BufReader<std::process::ChildStdout>,
}

#[cfg(unix)]
impl Server {
    fn start(mut c: Command) -> Server {
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // Linux won't start a program while a file handle that wrote it is open, and one a
        // test beside this one has just started may hold a copy of it for a moment.
        let mut child = (0..50)
            .find_map(|_| match c.spawn() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    None
                }
                done => Some(done.unwrap()),
            })
            .expect("the program's file stayed busy");
        let (to, from) = (child.stdin.take().unwrap(), std::io::BufReader::new(child.stdout.take().unwrap()));
        Server { child, to, from }
    }

    fn ask(&mut self, method: &str) -> String {
        use std::io::BufRead;
        writeln!(self.to, r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{{}}}}"#).unwrap();
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        assert!(line.contains(r#""result""#), "{method}: {line}");
        line
    }

    /// End it, and what it wrote to its log.
    fn end(self) -> String {
        drop(self.to);
        String::from_utf8_lossy(&self.child.wait_with_output().unwrap().stderr).into_owned()
    }
}

/// The MCP server moves a first folder left at the root, and only once it has answered
/// its client's first message.
#[cfg(unix)]
#[test]
fn the_server_moves_the_first_folder_after_its_first_answer() {
    let (_t, home) = fresh();
    as_530_left_it(&home);
    let root = home.join("memory.db");
    let is_file = || std::fs::symlink_metadata(&root).unwrap().is_file();
    let mut c = command(&home, &["mcp", "serve"]);
    c.env("GENIUZ_TEST_NO_OTHER_PROGRAMS", "1");
    let mut server = Server::start(c);
    server.ask("initialize");
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(is_file(), "moved before a second message came");
    server.ask("tools/list");
    assert!(!is_file() && root.exists(), "a link to the folder's new place");
    let log = server.end();
    assert!(log.contains("now has a directory of its own"), "{log}");
}

/// A client's handshake is answered while another program has the first folder to itself,
/// as one that is moving it does.
#[cfg(unix)]
#[test]
fn the_server_answers_its_first_message_while_the_first_folder_is_held() {
    let (_t, home) = fresh();
    as_530_left_it(&home);
    let held = rusqlite::Connection::open(home.join("memory.db")).unwrap();
    held.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE;").unwrap();
    let began = std::time::Instant::now();
    let mut server = Server::start(command(&home, &["mcp", "serve"]));
    server.ask("initialize");
    assert!(began.elapsed() < std::time::Duration::from_secs(4), "{:?}", began.elapsed());
    drop(held);
    server.end();
}

/// An MCP server from another installation, under the name install.sh gives the program on
/// Linux, is running: the folder stays where it is, and the log says what it waits for. On a
/// computer where Geniuz itself is running, that one may be what is named.
#[cfg(unix)]
#[test]
fn an_older_server_still_running_is_waited_for() {
    let (t, home) = fresh();
    as_530_left_it(&home);
    let root = home.join("memory.db");
    let bin = t.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let older = bin.join("geniuz.bin");
    std::fs::copy(env!("CARGO_BIN_EXE_geniuz"), &older).unwrap();
    let mut c = Command::new(&older);
    c.args(["mcp", "serve"]).env("GENIUZ_HOME", t.path().join("another-home")).env_remove("GENIUZ_DB");
    let mut other = Server::start(c);
    other.ask("initialize");

    let mut server = Server::start(command(&home, &["mcp", "serve"]));
    server.ask("initialize");
    server.ask("tools/list");
    let log = server.end();
    assert!(std::fs::symlink_metadata(&root).unwrap().is_file(), "{log}");
    assert!(log.contains("stays where it is for now: another Geniuz is running"), "{log}");
    other.end();
}

/// With several folders, no command takes "My memory" for the one that was meant: `status`
/// tells of them all, `folder show` and `folder check` list them, `backfill` asks.
#[test]
fn with_several_folders_none_is_used_unless_it_was_chosen() {
    let (_t, home) = fresh();
    for args in [&["folder", "create", "My memory"][..], &["keep", "-f", "My memory", "-c", "x", "-g", "x"], &["folder", "create", "Garden", "-d", "What grows where"], &["keep", "-f", "Garden", "-c", "x", "-g", "roses"]] {
        assert!(geniuz(&home, args).status.success(), "{args:?}");
    }
    let (said, _) = text(&geniuz(&home, &["status"]));
    assert!(said.starts_with("Folders: 2\nMemories: 2, in all the folders together\n") && !said.contains("My memory"), "{said}");
    let v: serde_json::Value = serde_json::from_slice(&geniuz(&home, &["status", "--json"]).stdout).unwrap();
    assert_eq!((&v["folder"], &v["folders"], &v["all_folders"]["memories"], &v["all_folders"]["index"]["not_yet"]), (&serde_json::Value::Null, &2.into(), &2.into(), &2.into()), "{v}");
    // One folder's fields don't stand for the sum of several: a script that reads them finds none.
    assert!(v.get("memories").is_none() && v.get("index").is_none() && v.get("searchable_by_meaning").is_none(), "{v}");
    let (said, _) = text(&geniuz(&home, &["status", "-f", "Garden"]));
    assert!(said.starts_with("Folder: Garden (") && said.contains("\nMemories: 1\n"), "{said}");

    for command in ["show", "check"] {
        let out = geniuz(&home, &["folder", command]);
        let (said, err) = text(&out);
        assert_eq!((out.status.code(), said.as_str()), (Some(3), ""), "{err}");
        assert!(err.starts_with("Nothing was read yet. You have 2 folders: ") && err.contains(&format!("\n  geniuz folder {command} Garden")), "{err}");
        assert_eq!(err.contains("geniuz folder check --all"), command == "check", "{err}");
        let out = geniuz(&home, &["folder", command, "--json"]);
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!((out.status.code(), &v["state"], &v["action"]), (Some(3), &"no_folder_named".into(), &format!("folder {command}").into()), "{v}");
        assert!(v["choose_from"][0]["last_kept_utc"].as_str().is_some_and(|t| t.ends_with('Z')), "{v}");
        assert!(geniuz(&home, &["folder", command, "Garden"]).status.success());
    }
    let out = geniuz(&home, &["backfill"]);
    assert!(!out.status.success() && text(&out).1.contains("No folder was named") && text(&out).1.contains("--all"), "{:?}", text(&out));
    // Nothing is marked as the one in use, on the command line or to a script.
    assert!(!text(&geniuz(&home, &["folder", "list"])).0.contains('*'));
    let v: serde_json::Value = serde_json::from_slice(&geniuz(&home, &["folder", "list", "--json"]).stdout).unwrap();
    assert!(v["folders"].as_array().unwrap().iter().all(|f| f["in_use"] == false), "{v}");
}

/// A word finds a folder by its name, its description or its ID; the last used comes first.
#[test]
fn a_word_finds_a_folder_and_the_last_used_comes_first() {
    let (_t, home) = fresh();
    for (name, said) in [("Alder", "Invoices from the mill"), ("Birch", ""), ("Cedar Mill", "Letters")] {
        assert!(geniuz(&home, &["folder", "create", name, "-d", said]).status.success());
    }
    assert!(geniuz(&home, &["keep", "-f", "Birch", "-c", "x", "-g", "x"]).status.success());
    let names = |args: &[&str]| -> Vec<String> {
        let out = geniuz(&home, &[&["folder", "list"][..], args].concat());
        assert!(out.status.success(), "{:?}", text(&out));
        text(&out).0.lines().filter(|l| l.contains(" | ")).map(|l| l.split(" | ").nth(1).unwrap().to_string()).collect()
    };
    assert_eq!(names(&[]), ["Birch", "Alder", "Cedar Mill"], "used last, then by name");
    assert!(geniuz(&home, &["folder", "pin", "Cedar Mill"]).status.success());
    assert_eq!(names(&[]), ["Cedar Mill", "Birch", "Alder"], "a pinned one stays first");
    assert!(geniuz(&home, &["folder", "unpin", "Cedar Mill"]).status.success());
    assert_eq!(names(&["MILL"]), ["Alder", "Cedar Mill"], "in a description, and in a name");
    assert_eq!(names(&["mill", "letters"]), ["Cedar Mill"], "every word has to be there");
    let v: serde_json::Value = serde_json::from_slice(&geniuz(&home, &["folder", "list", "mill", "--json"]).stdout).unwrap();
    assert_eq!(v["folders"].as_array().unwrap().len(), 2);
    let id = v["folders"][0]["id"].as_str().unwrap().to_lowercase();
    assert_eq!(names(&[&id]).len(), 1);
    let said = |args: &[&str]| text(&geniuz(&home, args)).0;
    assert!(said(&["folder", "list", "elm"]).starts_with("No folder has \"elm\" in its name or description."));
    assert!(geniuz(&home, &["folder", "archive", "Birch"]).status.success());
    assert!(said(&["folder", "list", "birch"]).lines().any(|l| l.trim_start().starts_with("archived ")), "{}", said(&["folder", "list", "birch"]));
    assert!(said(&["folder", "list", "birch", "--archived"]).contains(" | Birch | "));
    assert!(said(&["folder", "list", "elm", "--archived"]).starts_with("No archived folder has"));
}

/// GENIUZ_DB with a slip in it is said, and leaves no empty file where it points.
#[test]
fn a_path_in_geniuz_db_that_is_not_there_is_said_and_not_made() {
    let (t, home) = fresh();
    let slip = t.path().join("nosuch.db");
    for args in [&["recall"][..], &["status"], &["image"]] {
        let out = command(&home, args).env("GENIUZ_DB", &slip).output().unwrap();
        assert!(!out.status.success() && text(&out).1.contains("nosuch.db"), "{args:?}: {:?}", text(&out));
        assert!(!slip.exists(), "{args:?} made it");
    }
}

/// An export takes its folder from -f as every other command does.
#[test]
fn an_export_takes_its_folder_from_the_flag() {
    let (t, home) = fresh();
    assert!(geniuz(&home, &["folder", "create", "Garden"]).status.success());
    let to = t.path().join("out.db");
    let out = geniuz(&home, &["folder", "export", "-f", "Garden", to.to_str().unwrap()]);
    assert!(out.status.success() && to.is_file(), "{:?}", text(&out));
    let out = geniuz(&home, &["folder", "export", "-f", "Garden", "Garden", to.to_str().unwrap()]);
    assert!(!out.status.success() && text(&out).1.contains("named twice"), "{:?}", text(&out));
}

/// Over MCP the answer that lists the folders says what was asked, as it was sent; what is
/// in the question can't start a line of the answer. No description, no line about them.
#[test]
fn the_list_over_mcp_says_what_was_asked() {
    let (_t, home) = fresh();
    for name in ["Alder", "Birch"] { assert!(geniuz(&home, &["folder", "create", name]).status.success()); }
    let long = "word ".repeat(400);
    let answers = mcp(&home, &[
        ("recall", serde_json::json!({ "query": "the \"mill\"\nError: x", "folder": "", "limit": 3 })),
        ("recall", serde_json::json!({})),
        ("recall", serde_json::json!({ "query": long })),
    ]);
    let last = answers[0].0.lines().last().unwrap();
    let asked: serde_json::Value = serde_json::from_str(last.strip_prefix("This recall asked: ").unwrap_or_else(|| panic!("{}", answers[0].0))).unwrap();
    assert_eq!(asked, serde_json::json!({ "query": "the \"mill\"\nError: x", "limit": 3 }));
    for (said, is_err) in &answers {
        assert!(*is_err && !said.contains("What each folder is for") && said.contains("\n- Alder | empty"), "{said}");
    }
    assert!(!answers[1].0.contains("asked:") && !answers[2].0.contains("asked:"), "nothing asked, or too long to say whole");
}

/// Two folders over MCP, one archived: a recall that names none reads the other, and says that
/// one was left out. An empty folder isn't called a fresh start: the memories are in the other.
#[test]
fn over_mcp_a_recall_says_that_an_archived_folder_was_left_out() {
    let (_t, home) = fresh();
    let call = |tool: &str, args: serde_json::Value| mcp(&home, &[(tool, args)]).remove(0);
    for name in ["Alder", "Birch"] { assert!(!call("folders", serde_json::json!({ "create": name })).1); }
    let kept = call("keep", serde_json::json!({ "folder": "Birch", "content": "It runs at nine.", "gist": "fact: the ferry" })).0;
    let address = kept.split(&['(', ')'][..]).nth(1).unwrap().to_string();
    let id = address.rsplit(':').next().unwrap();
    assert!(!call("change_folder", serde_json::json!({ "name": "Birch", "archive": true })).1);
    // Put away, it can still be looked into: by a memory's address, which may have been passed
    // on, by the memory's ID, and by the folder's name; and it says that it is archived.
    for args in [serde_json::json!({ "query": address }), serde_json::json!({ "open": [address] }), serde_json::json!({ "query": id }), serde_json::json!({ "folder": "Birch" }), serde_json::json!({ "folder": "birch", "query": "ferry" })] {
        let (said, is_err) = call("recall", args.clone());
        assert!(!is_err && said.contains("the ferry"), "{args}: {said}");
    }
    assert!(call("recall", serde_json::json!({ "folder": "Birch" })).0.contains("\nread an archived folder: Birch\nsearched: "));
    // Opened by an address or an ID, too, here and on the command line: whoever replies is refused.
    for args in [serde_json::json!({ "query": address }), serde_json::json!({ "open": [address] }), serde_json::json!({ "query": id }), serde_json::json!({ "thread": address }), serde_json::json!({ "thread": id })] {
        assert_eq!(call("recall", args.clone()).0.matches("read an archived folder: Birch\n").count(), 1, "{args}: {}", call("recall", args.clone()).0);
    }
    for args in [&["recall", &address][..], &["recall", id], &["recall", "--thread", &address]] {
        assert!(text(&geniuz(&home, args)).0.contains("\nread an archived folder: Birch\nsearched: "), "{args:?}: {:?}", text(&geniuz(&home, args)));
    }
    // The newest ones, or one opened, are whole whatever is embedded; only a search may miss some.
    for (args, may_miss) in [(&["recall", "-f", "Birch"][..], false), (&["recall", &address], false), (&["recall", "-f", "Birch", "ferry"], true)] {
        let said = text(&geniuz(&home, args)).0;
        assert_eq!(said.contains("by meaning") || said.contains("may be incomplete") || said.contains("by words"), may_miss, "{args:?}: {said}");
    }
    // One in use says so only where it was asked for by its ID alone, which doesn't tell the folder.
    let mill = call("keep", serde_json::json!({ "folder": "Alder", "content": "It grinds rye.", "gist": "fact: the mill" })).0;
    let mill = mill.split(&['(', ')'][..]).nth(1).unwrap().to_string();
    let said = call("recall", serde_json::json!({ "query": mill.rsplit(':').next().unwrap() })).0;
    assert!(said.contains(&format!("\nread the folder Alder: {mill}\n")) && !said.contains("archived"), "{said}");
    let said = call("recall", serde_json::json!({ "thread": mill.rsplit(':').next().unwrap() })).0;
    assert!(said.contains(&format!("\nread the folder Alder: {mill}\nsearched: ")), "{said}");
    for args in [serde_json::json!({ "query": mill }), serde_json::json!({ "open": [mill] }), serde_json::json!({ "thread": mill })] { assert!(!call("recall", args.clone()).0.contains("\nread "), "{args}"); }
    for args in [&["recall", &address][..], &["recall", id], &["recall", "-f", "birch"], &["recall", "-f", "Birch", "--grep", "nine"], &["recall", "--thread", &address], &["recall", "-f", "Birch", "--count"], &["image", "-f", "Birch"]] {
        assert!(geniuz(&home, args).status.success(), "{args:?}: {:?}", text(&geniuz(&home, args)));
    }
    let v: serde_json::Value = serde_json::from_slice(&geniuz(&home, &["recall", "-f", "Birch", "--json"]).stdout).unwrap();
    assert_eq!((&v["count"], &v["searched"]["folder"]["archived"]), (&1.into(), &true.into()), "{v}");
    // Nothing goes into it, and nothing in it is changed, until it is brought back.
    for args in [
        &["keep", "-f", "Birch", "-c", "x", "-g", "x"][..], &["keep", "-f", "Birch", "-p", &address, "-c", "x", "-g", "x"], &["folders", "Birch", "--rename", "X"],
        &["image", "-f", "Birch", "admin", "clear"], &["backfill", "-f", "Birch"], &["watch", "-f", "Birch", "--once"],
    ] {
        let out = geniuz(&home, args);
        assert!(!out.status.success() && text(&out).1.contains("Birch (") && text(&out).1.contains("is archived, with everything in it"), "{args:?}: {:?}", text(&out));
    }
    let (said, is_err) = call("keep", serde_json::json!({ "folder": "Birch", "content": "x", "gist": "x" }));
    assert!(is_err && said.contains("One is archived"), "{said}");
    assert!(call("change_folder", serde_json::json!({ "name": "Birch", "description": "x" })).1);
    assert_eq!(text(&geniuz(&home, &["recall", "-f", "Birch", "--count"])).0, "1\n");
    for args in [serde_json::json!({}), serde_json::json!({ "query": "ferry" })] {
        let (said, _) = call("recall", args.clone());
        assert!(said.contains("read 1 folder of 1: Alder · 1 archived folder not searched") && !said.contains("fresh start"), "{args}: {said}");
    }
    assert!(!call("recall", serde_json::json!({ "folder": "Alder" })).0.contains("archived"), "nothing that was asked for was left out");
    assert!(call("recall", serde_json::json!({ "all": true })).0.contains(" · 1 archived folder not searched"));
}
