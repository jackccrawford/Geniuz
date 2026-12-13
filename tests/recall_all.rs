//! Recalling across every folder from the command line: the closing line and --json
//! say the window it was read in, and the folders it could not search are named.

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
/// keep.rs: no search model, no embedding service, so a query is looked for by keyword.
fn geniuz(home: &Path, args: &[&str]) -> Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("recall-all-test-{}", std::process::id()))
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

fn ok(out: Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn recall_all_names_its_window_and_the_folders_it_could_not_search() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    make_my_memory(&home);
    ok(geniuz(&home, &["keep", "-f", "My memory", "-c", "pricing is per seat", "-g", "pricing"]));
    // A folder on a drive that is unplugged now.
    let drive = t.path().join("drive");
    ok(geniuz(&home, &["folder", "create", "OnDrive", "--at", drive.to_str().unwrap()]));
    std::fs::rename(&drive, t.path().join("unplugged")).unwrap();

    let sep = std::path::MAIN_SEPARATOR;
    for args in [vec!["recall", "--all", "pricing", "--until", "2020-01-01"], vec!["recall", "--all", "--until", "2020-01-01"]] {
        let text = ok(geniuz(&home, &args));
        assert!(text.starts_with("No memories found.\n"), "{text}");
        assert!(text.contains("\nNot searched:\n"), "{text}");
        assert!(text.lines().any(|l| l.starts_with("  ") && l.ends_with(&format!("{sep}drive: can't be reached right now"))), "{text}");
        let last = text.lines().last().unwrap();
        assert!(last.starts_with("searched: 1 folder · 0 memories · ") && last.ends_with(" · until 2020-01-01"), "{text}");
    }

    let json: serde_json::Value = serde_json::from_str(&ok(geniuz(&home, &["recall", "--all", "pricing", "--since", "7d", "--json"]))).unwrap();
    assert_eq!(json["count"], 1, "{json}");
    assert_eq!(json["searched"]["since"], "7d", "{json}");
    assert_eq!(json["searched"]["mode"], "keyword \"pricing\"", "{json}");
    let missed = json["folders_not_searched"].as_array().cloned().unwrap_or_default();
    assert_eq!(missed.len(), 1, "{json}");
    assert_eq!(missed[0]["reason"], "can't be reached right now", "{json}");
}

/// A directory's name is chosen by whoever made it, and anyone who can write in a
/// directory the person added can make one: a control character in it would act on the
/// terminal. A path named under 'Not searched' shows each as U+FFFD, with --grep or
/// without.
#[cfg(unix)]
#[test]
fn recall_all_shows_a_not_searched_path_with_its_control_characters_replaced() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    make_my_memory(&home);
    ok(geniuz(&home, &["keep", "-f", "My memory", "-c", "pricing is per seat", "-g", "pricing"]));
    let shared = t.path().join("shared");
    ok(geniuz(&home, &["folder", "create", "Shared", "--at", shared.to_str().unwrap()]));
    let odd = shared.join("x\u{1b}]0;title\u{7}y");
    std::fs::create_dir(&odd).unwrap();
    std::fs::write(odd.join("station.db"), b"").unwrap();
    for args in [vec!["recall", "--all", "pricing"], vec!["recall", "--all"], vec!["recall", "--all", "--grep", "pricing"]] {
        let text = ok(geniuz(&home, &args));
        assert!(text.contains("\nNot searched:\n") && text.contains("x\u{FFFD}]0;title\u{FFFD}y"), "{args:?}: {text:?}");
        assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'), "{args:?}: {text:?}");
    }
}
