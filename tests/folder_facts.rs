//! A folder's facts and soundness, as a script sees them: what is printed where, and
//! the exit code.

use std::path::Path;
use std::process::Output;


/// A data directory made by 5.3.1 or later has no first folder: the folder these tests
/// keep in, "My memory", is made the way a person would make it.
fn make_my_memory(home: &std::path::Path) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(["folder", "create", "My memory"])
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// The program, with a data directory of its own and nothing of the person's, as in
/// keep.rs: the search model is neither loaded nor fetched, and no helper is reached.
fn geniuz(home: &Path, args: &[&str]) -> Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("facts-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_MODELS_PATH")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(home)
        .output()
        .unwrap()
}

/// Where "My memory" is: in the directory named by its ID, the only folder here.
fn my_memory_db(home: &std::path::Path) -> std::path::PathBuf {
    let dbs: Vec<_> = std::fs::read_dir(home).unwrap().flatten()
        .map(|e| e.path().join("memory.db")).filter(|p| p.is_file()).collect();
    let [db] = dbs.as_slice() else { panic!("{dbs:?}") };
    db.clone()
}

fn scratch() -> (tempfile::TempDir, std::path::PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    make_my_memory(&home);
    // These tests read without naming a folder, from this directory: it names the folder.
    std::fs::write(home.join(".geniuz-folder"), "My memory\n").unwrap();
    (t, home)
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Sound: exit 0. Not sound: the report still on standard output (JSON a script can
/// read), the summary on standard error, exit 1. The file is only read.
#[test]
fn folder_check_exits_1_with_its_report_when_a_folder_is_not_sound() {
    let (_t, home) = scratch();
    let out = geniuz(&home, &["folder", "check"]);
    assert!(out.status.success(), "{}{}", text(&out.stdout), text(&out.stderr));
    assert!(text(&out.stdout).starts_with("My memory (") && text(&out.stdout).trim_end().ends_with("): sound"), "{}", text(&out.stdout));

    let db = my_memory_db(&home);
    rusqlite::Connection::open(&db).unwrap().execute_batch("DROP TRIGGER prevent_memory_delete;").unwrap();
    let before = std::fs::read(&db).unwrap();
    let out = geniuz(&home, &["folder", "check", "--all", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}{}", text(&out.stdout), text(&out.stderr));
    let v: serde_json::Value = serde_json::from_str(&text(&out.stdout)).unwrap_or_else(|e| panic!("{e}: {}", text(&out.stdout)));
    assert_eq!(v["ok"], false);
    assert_eq!(v["folders"][0]["guards_missing"], serde_json::json!(["prevent_memory_delete"]));
    assert_eq!(text(&out.stderr).trim(), "1 of 1 folder not sound.");
    assert_eq!(std::fs::read(&db).unwrap(), before, "a check changes nothing");
}

/// status --json keeps what it had and adds the folder, its index, images and threads;
/// the human status ends with one line more, on threads.
#[test]
fn status_gives_a_folders_facts_as_data_and_ends_with_its_threads() {
    let (_t, home) = scratch();
    let keep = |args: &[&str]| {
        let out = geniuz(&home, &[&["keep", "-f", "My memory"][..], args].concat());
        assert!(out.status.success(), "{}", text(&out.stderr));
        text(&out.stdout)
    };
    let first = keep(&["-c", "the question", "-g", "question"]);
    let root = first.split_whitespace().find(|w| w.len() == 17 && w.contains(':'))
        .unwrap_or_else(|| panic!("no address in {first}")).to_string();
    keep(&["-c", "the answer", "-g", "answer", "-p", &root]);
    keep(&["-c", "on its own", "-g", "alone"]);

    let out = geniuz(&home, &["status", "--json"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let v: serde_json::Value = serde_json::from_str(&text(&out.stdout)).unwrap();
    for kept in ["memories", "searchable_by_meaning", "data_dir"] {
        assert!(v.get(kept).is_some(), "{kept} is gone: {v}");
    }
    assert_eq!(v["memories"], 3);
    assert_eq!(v["folder"]["name"], "My memory");
    assert_eq!(v["folder"]["path"], serde_json::json!(my_memory_db(&home)));
    assert_eq!(v["folder"]["id"].as_str().map(str::len), Some(8));
    assert!(v["folder"]["created"].is_string(), "{v}");
    assert_eq!(v["threads"], serde_json::json!({ "started": 1, "replies": 1, "alone": 1, "parent_missing": 0 }));
    // No search model here: nothing has a vector yet. Where the search engine itself
    // can't run on this computer, that is said instead, with the reason.
    assert_eq!(v["index"], serde_json::json!({ "by_meaning": 0, "not_yet": 3, "gists": 0 }));
    assert_eq!(v["images"], serde_json::json!({ "count": 0, "bytes": 0, "withdrawn": 0 }));
    match v["search_by_meaning"].as_str() {
        Some("partial") => assert!(v.get("reason").is_none(), "{v}"),
        Some("cannot_run") => assert!(v["reason"].as_str().is_some_and(|r| !r.is_empty()), "{v}"),
        other => panic!("{other:?}: {v}"),
    }

    let out = geniuz(&home, &["status"]);
    let human = text(&out.stdout);
    assert_eq!(human.lines().last(), Some("Threads: 1 with replies, holding 1 reply; 1 memory stands alone"), "{human}");
    assert!(human.lines().rev().nth(1).is_some_and(|l| l.starts_with("Data directory: ")), "the lines before stay as they were: {human}");
}
