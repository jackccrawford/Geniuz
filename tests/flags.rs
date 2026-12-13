//! Flags on the command line that ask for one thing together with another: the
//! command does both, or refuses and says why, and never quietly drops one.

use std::path::Path;
use std::process::{Command, Output};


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
/// tests/keep.rs: memories are kept unembedded and found by their words.
fn geniuz(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("flags-test-{}", std::process::id()))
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

/// A data directory whose My memory holds two memories; gives the first one's address.
fn scratch() -> (tempfile::TempDir, String) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    make_my_memory(home);
    // These tests read without naming a folder, from this directory: it names the folder.
    std::fs::write(home.join(".geniuz-folder"), "My memory\n").unwrap();
    let mut address = String::new();
    for (content, gist) in [("alpha vendor note", "vendor"), ("beta unrelated note", "other")] {
        let out = geniuz(home, &["keep", "-f", "My memory", "-c", content, "-g", gist, "--json"]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        if address.is_empty() {
            let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            address = v["address"].as_str().unwrap().to_string();
        }
    }
    (t, address)
}

fn text(out: &Output) -> (String, String) {
    (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// `recall help` on its own shows recall's help. With anything else given it is a
/// search for the word, so `--json` still gives JSON.
#[test]
fn help_with_other_flags_is_a_search_for_the_word() {
    let (t, _) = scratch();
    let (stdout, _) = text(&geniuz(t.path(), &["recall", "help"]));
    assert!(stdout.contains("Usage:"), "{stdout}");
    let out = geniuz(t.path(), &["recall", "--json", "help"]);
    let (stdout, stderr) = text(&out);
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("not JSON ({e}): {stdout}{stderr}"));
    assert_eq!(v["action"], "recall");
}

/// `--random` shows one memory chosen at random, so a search or an address given with
/// it would be dropped: refused instead. An empty query, as a script's empty variable
/// gives, is no query.
#[test]
fn random_with_a_search_or_an_address_is_refused() {
    let (t, address) = scratch();
    for query in ["vendor", address.as_str()] {
        let out = geniuz(t.path(), &["recall", "--random", query]);
        let (stdout, stderr) = text(&out);
        assert!(!out.status.success(), "{query}: {stdout}");
        assert!(stderr.contains("--random"), "{query}: {stderr}");
    }
    for args in [&["recall", "--random"][..], &["recall", "--random", ""][..]] {
        let out = geniuz(t.path(), args);
        assert!(out.status.success(), "{args:?}: {}", text(&out).1);
    }
}

/// `backfill --all` reads every folder, so a folder named with -f is refused, as
/// `recall --all` refuses it, rather than passed over.
#[test]
fn backfill_all_with_a_folder_is_refused() {
    let (t, _) = scratch();
    let out = geniuz(t.path(), &["-f", "My memory", "backfill", "--all"]);
    let (stdout, stderr) = text(&out);
    assert!(!out.status.success(), "{stdout}");
    assert!(stderr.contains("--all"), "{stderr}");
}

/// With a limit of 0 nothing is shown, and that is not "nothing found": the closing
/// line still says what the folder holds.
#[test]
fn a_limit_of_zero_does_not_say_nothing_was_found() {
    let (t, _) = scratch();
    for args in [&["recall", "-l", "0"][..], &["recall", "-l", "0", "vendor"][..], &["recent", "-l", "0"][..]] {
        let (stdout, stderr) = text(&geniuz(t.path(), args));
        assert!(!stdout.contains("No memories found"), "{args:?}: {stdout}{stderr}");
        assert!(stdout.contains('2'), "{args:?}: {stdout}");
    }
}

/// `watch --exec` runs its command with sh. Where there is none (Windows, outside a
/// shell such as Git Bash) every memory's command failed to start, one after another,
/// and `--once` still exited 0 (found in a reviewer's hands-on pass on Windows,
/// 10 Dec 2026). It now says so once, before watching, and nothing is run.
#[test]
fn watch_exec_with_no_sh_to_run_it_says_so_at_once() {
    let (t, address) = scratch();
    let nothing_here = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(["watch", "--once", "--since", &address, "--exec", "echo {uuid}"])
        .env("GENIUZ_HOME", t.path())
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env("PATH", nothing_here.path())
        .env_remove("GENIUZ_DB")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(t.path())
        .output()
        .unwrap();
    let (stdout, stderr) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{stdout}{stderr}");
    assert!(stderr.contains("no sh was found"), "{stderr}");
    assert!(!stderr.contains("exec failed"), "it went on to try each memory: {stderr}");
}
