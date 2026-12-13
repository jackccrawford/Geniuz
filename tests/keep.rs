//! Keeping from the command line: only into the folder named with -f, and -c @FILE keeps
//! the file's words.

use std::path::Path;
use std::process::{Command, Output};

/// The program, with a data directory of its own and nothing of the person's: no
/// GENIUZ_DB, no search helper (on Windows its pipe is not in the data directory, so it
/// gets a name of its own), no embedding service. The data directory's `models` is a
/// file (see `scratch`), so the search model is neither loaded nor fetched; memories are
/// kept unembedded.
fn command(home: &Path, cwd: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_geniuz"));
    c.args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("keep-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_MODELS_PATH")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(cwd);
    c
}

fn geniuz(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    command(home, cwd, args).output().unwrap()
}

/// A scratch place: a data directory holding My memory, and a directory to start in.
/// Where "My memory" is: in the directory named by its ID, the only folder here.
fn my_memory_db(home: &Path) -> std::path::PathBuf {
    let dbs: Vec<_> = std::fs::read_dir(home).unwrap().flatten()
        .map(|e| e.path().join("memory.db")).filter(|p| p.is_file()).collect();
    let [db] = dbs.as_slice() else { panic!("{dbs:?}") };
    db.clone()
}

fn scratch() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let (home, cwd) = (t.path().join("home"), t.path().join("work"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    // A data directory made by 5.3.1 has no first folder: the one these tests use is made.
    let out = geniuz(&home, &cwd, &["folder", "create", "My memory"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    (t, home, cwd)
}

fn memories(db: &Path) -> Vec<String> {
    let db = geniuz::db::DatabaseManager::open_existing(&db.to_string_lossy()).unwrap();
    db.recent(10).unwrap().iter().map(|e| db.get_full_content(&e.memory_uuid).unwrap().unwrap_or_default()).collect()
}

/// A memory can't be moved once kept, so keep and capture write only to the folder named
/// with -f: never to the one a .geniuz-folder file or GENIUZ_DB would choose for reading.
#[test]
fn keep_and_capture_without_a_folder_are_refused_and_keep_nothing() {
    let (_t, home, cwd) = scratch();
    std::fs::write(cwd.join(".geniuz-folder"), "My memory\n").unwrap();
    std::fs::write(cwd.join("notes.md"), "Some notes worth keeping.\n").unwrap();
    let db = my_memory_db(&home);
    for args in [
        &["keep", "-c", "x", "-g", "g"][..],
        &["capture", "notes.md"][..],
        &["capture", "--dry-run", "notes.md"][..],
    ] {
        for with_db in [false, true] {
            let mut cmd = command(&home, &cwd, args);
            if with_db {
                cmd.env("GENIUZ_DB", &db);
            }
            let out = cmd.output().unwrap();
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "{args:?} (GENIUZ_DB set: {with_db}) ran: {}", String::from_utf8_lossy(&out.stdout));
            assert!(stderr.contains("Name the folder"), "{args:?}: {stderr}");
        }
    }
    assert!(memories(&db).is_empty(), "a memory was kept in a folder nobody named");
}

#[test]
fn keep_with_an_at_file_keeps_the_files_words() {
    let (_t, home, cwd) = scratch();
    let text = "The words in the file.\nTwo lines of them.\n";
    std::fs::write(cwd.join("notes.md"), text).unwrap();
    let out = geniuz(&home, &cwd, &["keep", "-f", "My memory", "-c", "@notes.md", "-g", "notes"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let kept = memories(&my_memory_db(&home));
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].trim_end(), text.trim_end(), "the file's words were not what was kept");

    // A file that isn't there keeps nothing, and says which.
    let out = geniuz(&home, &cwd, &["keep", "-f", "My memory", "-c", "@missing.md", "-g", "notes"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("missing.md"), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(memories(&my_memory_db(&home)).len(), 1);
}

/// Words that begin with @ are read as a file's name. When there is no such file, the
/// refusal says so and how such words are kept; when there is one, stderr says which
/// file the words came from, and the Kept line on stdout stays as 5.2.0 printed it, a
/// single line a script can take the address from.
#[test]
fn content_that_begins_with_at_says_what_it_was_read_as() {
    let (_t, home, cwd) = scratch();
    let out = geniuz(&home, &cwd, &["keep", "-f", "My memory", "-c", "@sam: the build is green", "-g", "status"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(stderr.contains("a file"), "{stderr}");
    // The pipe is offered where it keeps the words as they are: not on Windows, where
    // cmd.exe's echo keeps the quote marks.
    assert_eq!(stderr.contains("-c -"), !cfg!(windows), "{stderr}");
    assert!(memories(&my_memory_db(&home)).is_empty());
    // The way the refusal gives first works in every shell: a space before the @,
    // which is not kept.
    assert!(stderr.contains("-c \" @...\""), "{stderr}");
    let out = geniuz(&home, &cwd, &["keep", "-f", "My memory", "-c", " @sam: the build is green", "-g", "status"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(memories(&my_memory_db(&home)), vec!["@sam: the build is green".to_string()]);

    std::fs::write(cwd.join("TODO"), "The file's words.\n").unwrap();
    let out = geniuz(&home, &cwd, &["keep", "-f", "My memory", "-c", "@TODO", "-g", "todo"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("✅ Kept ") && stdout.trim_end().lines().count() == 1, "{stdout}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("The words came from the file: TODO"), "{}", String::from_utf8_lossy(&out.stderr));
    let out = geniuz(&home, &cwd, &["keep", "-f", "My memory", "-c", "@TODO", "-g", "todo", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["content_file"], "TODO");

    // Through the pipe the words are kept as they are.
    let mut c = command(&home, &cwd, &["keep", "-f", "My memory", "-c", "-", "-g", "status"]);
    let mut child = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), b"@sam: the build is green").unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    assert!(memories(&my_memory_db(&home)).iter().any(|m| m == "@sam: the build is green"));
}
