//! `geniuz mcp install` and `geniuz mcp status`, run as a person runs them, against a
//! Claude Desktop config in a home directory made for the test.
//!
//! Only where the config's place follows HOME (macOS and Linux). On Windows it is a Known
//! Folder that a test can't move, so there this file runs nothing: a test here would
//! write to the person's own config. Each test first asks `mcp status` where the config
//! is, and stops unless that is inside its own directory.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A home directory with nothing of the person's in it. `models` in each data directory
/// is a file, so the search model is neither loaded nor fetched.
struct Scratch {
    _tmp: tempfile::TempDir,
    home: PathBuf,
}

fn scratch() -> Scratch {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap().join("home");
    std::fs::create_dir_all(&home).unwrap();
    Scratch { _tmp: tmp, home }
}

/// A data directory inside the scratch home.
fn data_dir(s: &Scratch, name: &str) -> PathBuf {
    let dir = s.home.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("models"), "No search model here.\n").unwrap();
    dir
}

/// The program, as started from a shell whose GENIUZ_HOME is `shell_home` (or unset).
fn geniuz(s: &Scratch, shell_home: Option<&Path>, args: &[&str]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_geniuz"));
    c.args(args)
        .env("HOME", &s.home)
        .env("XDG_CONFIG_HOME", s.home.join(".config"))
        .env("GENIUZ_EMBED_SOCKET", format!("mcp-install-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_MODELS_PATH")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(&s.home);
    match shell_home {
        Some(home) => c.env("GENIUZ_HOME", home),
        None => c.env_remove("GENIUZ_HOME"),
    };
    c.output().unwrap()
}

fn out(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// Where this program would write Claude's config, read from `mcp status`. Panics unless
/// it is inside the scratch home, so nothing below can touch a real config.
fn config_inside(s: &Scratch, shell_home: Option<&Path>) -> PathBuf {
    let said = out(&geniuz(s, shell_home, &["mcp", "status"]));
    // Every config it names, since install writes every one of them.
    let paths: Vec<PathBuf> = said
        .lines()
        .map(|l| l.trim().trim_start_matches("Config: ").trim_end_matches(" (not present)"))
        .filter(|l| l.ends_with("claude_desktop_config.json"))
        .map(PathBuf::from)
        .collect();
    assert!(!paths.is_empty(), "mcp status named no config: {said}");
    for path in &paths {
        assert!(path.starts_with(&s.home), "a config is outside the test's own home, so nothing is run: {}", path.display());
    }
    assert_eq!(paths.len(), 1, "the tests below read one config: {said}");
    paths.into_iter().next().unwrap()
}

fn entry_env(config: &Path) -> serde_json::Value {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(config).unwrap()).unwrap();
    v["mcpServers"]["Geniuz"]["env"].clone()
}

/// The installer's call, then an install by hand, then the way back to the default:
/// what the entry holds after each, and what install and status say of it.
#[test]
fn an_install_by_hand_keeps_the_data_folder_and_says_so() {
    let s = scratch();
    let default = data_dir(&s, ".geniuz");
    let chosen = data_dir(&s, "chosen");
    let config = config_inside(&s, None);
    let chosen_s = chosen.to_string_lossy().into_owned();

    // A first install that names no folder: status says the entry names none, and where
    // Claude's Geniuz then keeps its notes.
    let said = out(&geniuz(&s, None, &["mcp", "install"]));
    assert!(!said.contains("Data folder:"), "{said}");
    let said = out(&geniuz(&s, None, &["mcp", "status"]));
    assert!(said.contains(&format!("Data folder: none is named in the entry, so Claude's Geniuz uses its default, {}", default.display())), "{said}");

    // As an installer does it: the folder is given.
    let said = out(&geniuz(&s, None, &["mcp", "install", "--env", &format!("GENIUZ_HOME={chosen_s}")]));
    assert!(said.lines().any(|l| l.trim() == format!("Data folder: {chosen_s}")), "{said}");
    assert!(!said.contains("kept from the entry"), "{said}");
    assert_eq!(entry_env(&config), serde_json::json!({ "GENIUZ_HOME": chosen_s }));

    // By hand, naming nothing: the folder is still there, and install says it kept it.
    let said = out(&geniuz(&s, None, &["mcp", "install"]));
    assert!(said.contains(&format!("Data folder: {chosen_s} (kept from the entry that was there")), "{said}");
    assert_eq!(entry_env(&config), serde_json::json!({ "GENIUZ_HOME": chosen_s }));

    // Status shows the folder Claude is given, and says the rest is about this shell's own.
    let said = out(&geniuz(&s, None, &["mcp", "status"]));
    assert!(said.contains(&format!("Data folder: {chosen_s} (the one Claude's Geniuz is given)")), "{said}");
    assert!(said.contains(&format!("In this command's own data directory, {}:", default.display())), "{said}");

    // A folder that isn't there is written, with a word that nothing is there.
    let missing = s.home.join("mistyped").to_string_lossy().into_owned();
    let said = out(&geniuz(&s, None, &["mcp", "install", "--env", &format!("GENIUZ_HOME={missing}")]));
    assert!(said.contains("There is no folder at that path yet"), "{said}");
    assert_eq!(entry_env(&config), serde_json::json!({ "GENIUZ_HOME": missing }));

    // A path that is a file is called that: Geniuz can't use it at all.
    let file = s.home.join("a-file");
    std::fs::write(&file, "not a folder").unwrap();
    let said = out(&geniuz(&s, None, &["mcp", "install", "--env", &format!("GENIUZ_HOME={}", file.display())]));
    assert!(said.contains("That path is a file, not a folder"), "{said}");
    let said = out(&geniuz(&s, None, &["mcp", "status"]));
    assert!(said.contains("That path is a file, not a folder"), "{said}");

    // The way back to the default: nothing after the equals sign.
    let said = out(&geniuz(&s, None, &["mcp", "install", "--env", "GENIUZ_HOME="]));
    assert!(said.contains(&format!("Data folder: the default, {} (the entry's GENIUZ_HOME is empty)", default.display())), "{said}");
    let said = out(&geniuz(&s, None, &["mcp", "status"]));
    assert!(said.contains(&format!("Data folder: the default, {} (the entry's GENIUZ_HOME is empty)", default.display())), "{said}");
    assert!(!said.contains("In this command's own data directory"), "{said}");

    // From a shell whose GENIUZ_HOME is elsewhere, the entry that names none still gives
    // Claude the default: status says its own lines are about this shell's directory.
    let said = out(&geniuz(&s, Some(&chosen), &["mcp", "status"]));
    assert!(said.contains(&format!("In this command's own data directory, {}:", chosen.display())), "{said}");
}

/// A kept data folder that is not a full path would stop Geniuz starting for Claude.
/// Status says so, and an install by hand leaves it out and says that.
#[test]
fn a_data_folder_that_is_not_a_full_path_is_said_and_left_out() {
    let s = scratch();
    data_dir(&s, ".geniuz");
    let config = config_inside(&s, None);
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, r#"{"mcpServers":{"Geniuz":{"command":"/gone/geniuz","env":{"GENIUZ_HOME":"notes","OTHER":"x"}}}}"#).unwrap();

    let said = out(&geniuz(&s, None, &["mcp", "status"]));
    assert!(said.contains("Data folder: \"notes\" is not a full path"), "{said}");

    let said = out(&geniuz(&s, None, &["mcp", "install"]));
    assert!(said.contains("not a full path (\"notes\")") && said.contains("left out"), "{said}");
    assert_eq!(entry_env(&config), serde_json::json!({ "OTHER": "x" }));
}

/// "N memories, and Claude will find them" counts this shell's own data directory. It
/// is said only where the entry gives Claude that same directory. The data directory
/// here is one a Geniuz before 5.3.1 left, with a first folder: the only kind where
/// Claude, naming no folder, reads one folder.
#[test]
fn the_memories_claude_will_find_are_counted_only_in_the_folder_claude_reads() {
    let s = scratch();
    data_dir(&s, ".geniuz");
    let notes = data_dir(&s, "notes");
    let other = data_dir(&s, "other");
    config_inside(&s, Some(&notes));

    for args in [
        &["folder", "create", "My memory"][..],
        &["keep", "-f", "My memory", "-c", "The harbor survey is due in March.", "-g", "plan: harbor survey"],
    ] {
        let o = geniuz(&s, Some(&notes), args);
        assert!(o.status.success(), "{:?}: {}", args, out(&o));
    }
    // Where a Geniuz before 5.3.1 kept its first folder: the file at the root.
    let dir = std::fs::read_dir(&notes)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.join("memory.db").is_file())
        .expect("the folder was made");
    for end in ["", "-wal", "-shm"] {
        let from = dir.join(format!("memory.db{end}"));
        if from.exists() {
            std::fs::rename(&from, notes.join(format!("memory.db{end}"))).unwrap();
        }
    }
    std::fs::remove_dir(&dir).unwrap();

    let find_them = "and Claude will find them";
    let notes_s = notes.to_string_lossy().into_owned();

    // The entry gives Claude this shell's directory: the count is said.
    let said = out(&geniuz(&s, Some(&notes), &["mcp", "install", "--env", &format!("GENIUZ_HOME={notes_s}")]));
    assert!(said.contains("has 1 memories") && said.contains(find_them), "{said}");
    // Kept on a plain install from the same shell: still said.
    let said = out(&geniuz(&s, Some(&notes), &["mcp", "install"]));
    assert!(said.contains(find_them), "{said}");

    // The entry gives Claude another directory: nothing is said of this shell's.
    let said = out(&geniuz(&s, Some(&notes), &["mcp", "install", "--env", &format!("GENIUZ_HOME={}", other.display())]));
    assert!(!said.contains(find_them), "{said}");
    // The entry names none, so Claude reads the default, which is not this shell's.
    let said = out(&geniuz(&s, Some(&notes), &["mcp", "install", "--env", "GENIUZ_HOME="]));
    assert!(!said.contains(find_them), "{said}");
    // Where nobody asked for the default, that is said, with how Claude gets this one.
    let config = config_inside(&s, Some(&notes));
    for start in ["{}", r#"{"mcpServers":{"geniuz":{"command":"/gone/geniuz"}}}"#] {
        std::fs::write(&config, start).unwrap();
        let said = out(&geniuz(&s, Some(&notes), &["mcp", "install"]));
        assert!(said.contains("Claude will use the default folder") && said.contains(&format!("--env \"GENIUZ_HOME={notes_s}\"")), "{said}");
    }
    let said = out(&geniuz(&s, Some(&notes), &["mcp", "install", "--env", &format!("GENIUZ_HOME={notes_s}")]));
    assert!(!said.contains("Claude will use the default folder"), "{said}");
    let said = out(&geniuz(&s, None, &["mcp", "install"]));
    assert!(!said.contains("Claude will use the default folder"), "kept from the entry: {said}");
}

/// A config whose "mcpServers" is a list is not one Claude reads servers from. Install
/// used to stop part-way on it; now it says why, changes nothing, and status says the same
/// before anyone runs it.
#[test]
fn a_config_of_another_shape_is_said_and_left_as_it_is() {
    let s = scratch();
    data_dir(&s, ".geniuz");
    let config = config_inside(&s, None);
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let odd = r#"{"mcpServers": ["Geniuz"], "theme": "dark"}"#;
    std::fs::write(&config, odd).unwrap();
    let why = r#"its "mcpServers" is a list, not servers by name"#;

    let said = out(&geniuz(&s, None, &["mcp", "status"]));
    assert!(said.contains(&format!("Geniuz: not installed, and 'geniuz mcp install' would leave this file as it is: {why}")), "{said}");
    assert!(!said.contains("to add Geniuz to Claude Desktop"), "status suggests an install that would change nothing: {said}");

    let o = geniuz(&s, None, &["mcp", "install"]);
    let said = out(&o);
    assert!(!o.status.success(), "{said}");
    assert!(!said.contains("panicked"), "{said}");
    assert!(said.contains("Couldn't add Geniuz to Claude Desktop's config:"), "{said}");
    assert!(said.contains(&format!("{}: {why}, so nothing in it was changed", config.display())), "{said}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), odd);
    let beside: Vec<_> = std::fs::read_dir(config.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(beside.len(), 1, "nothing is left beside the config: {beside:?}");

    // Put right by hand, the same command adds the entry and keeps the rest.
    std::fs::write(&config, r#"{"mcpServers": {}, "theme": "dark"}"#).unwrap();
    let o = geniuz(&s, None, &["mcp", "install"]);
    assert!(o.status.success(), "{}", out(&o));
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    assert!(v["mcpServers"]["Geniuz"]["command"].is_string() && v["theme"] == "dark", "{v}");
}

/// `mcp uninstall` takes out the entry that starts this program, or one whose program is
/// gone, and nothing else: another Geniuz that is there stays, and so does the rest.
#[test]
fn uninstall_takes_out_its_own_entry_and_leaves_the_rest() {
    let s = scratch();
    let shell = data_dir(&s, "shell");
    let config = config_inside(&s, Some(&shell));
    let said = out(&geniuz(&s, Some(&shell), &["mcp", "uninstall"]));
    assert!(said.contains("isn't in Claude Desktop's config") && !config.exists(), "nothing there, and nothing made: {said}");

    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, r#"{"theme":"dark","mcpServers":{"files":{"command":"/usr/bin/true"},"geniuz":{"command":"/gone/geniuz","args":["mcp","serve"]}}}"#).unwrap();
    assert!(geniuz(&s, Some(&shell), &["mcp", "install"]).status.success());
    let read = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&config).unwrap()).unwrap();
    assert!(read()["mcpServers"]["Geniuz"].is_object());
    let said = out(&geniuz(&s, Some(&shell), &["mcp", "uninstall"]));
    assert!(said.contains("Taken out of") && said.contains("Your memories are as they were"), "{said}");
    assert_eq!(read(), serde_json::json!({ "theme": "dark", "mcpServers": { "files": { "command": "/usr/bin/true" } } }));

    // A program that is gone is taken out; another Geniuz that is there is left, and named.
    std::fs::write(&config, r#"{"mcpServers":{"GENIUZ":{"command":"/gone/geniuz"}}}"#).unwrap();
    assert!(out(&geniuz(&s, Some(&shell), &["mcp", "uninstall"])).contains("Taken out of"));
    let other = r#"{"mcpServers":{"Geniuz":{"command":"/usr/bin/true"}}}"#;
    std::fs::write(&config, other).unwrap();
    let said = out(&geniuz(&s, Some(&shell), &["mcp", "uninstall"]));
    assert!(said.contains("doesn't start this Geniuz: /usr/bin/true") && std::fs::read_to_string(&config).unwrap() == other, "{said}");

    // A way to a Geniuz that isn't this one stays too: over ssh, in a container, by address, by
    // a path from the home, or on a drive that is out. The bare name is this one.
    for entry in [
        r#"{"command":"ssh","args":["box","geniuz","mcp","serve"]}"#, r#"{"command":"docker","args":["run","-i","geniuz"]}"#, r#"{"command":"wsl"}"#,
        r#"{"url":"https://example.org/mcp"}"#, r#"{"command":"~/bin/geniuz"}"#, r#"{"command":"/Volumes/Not Here/geniuz"}"#,
    ] {
        let was = format!(r#"{{"mcpServers":{{"geniuz":{entry}}}}}"#);
        std::fs::write(&config, &was).unwrap();
        let said = out(&geniuz(&s, Some(&shell), &["mcp", "uninstall"]));
        assert!(said.contains("Left in") && std::fs::read_to_string(&config).unwrap() == was, "{entry}: {said}");
    }
    // Nor does an install take such a way out, by its name alone: it says why, and how both can be there.
    let was = r#"{"mcpServers":{"geniuz":{"command":"wsl","args":["geniuz","mcp","serve"]}}}"#;
    std::fs::write(&config, was).unwrap();
    let run = geniuz(&s, Some(&shell), &["mcp", "install"]);
    assert!(!run.status.success() && out(&run).contains("starts something else (wsl)") && out(&run).contains("another name") && std::fs::read_to_string(&config).unwrap() == was, "{}", out(&run));
    // With the mark some Windows editors put first, it is read all the same.
    std::fs::write(&config, "\u{feff}{\"mcpServers\":{\"Geniuz\":{\"command\":\"geniuz\"}},\"theme\":\"dark\"}").unwrap();
    assert!(out(&geniuz(&s, Some(&shell), &["mcp", "uninstall"])).contains("Taken out of") && read()["theme"] == "dark");

    // A file that isn't settings is refused and stays as it was.
    std::fs::write(&config, "{ not settings").unwrap();
    let run = geniuz(&s, Some(&shell), &["mcp", "uninstall"]);
    assert!(!run.status.success() && out(&run).contains("nothing in it was changed") && std::fs::read_to_string(&config).unwrap() == "{ not settings");
}

/// What `mcp install --json` answers, which the Windows installer reads for its last page by
/// the very text looked for here (ClaudeSaid and ConnectClaude in installer/windows/Geniuz.iss).
#[test]
fn install_says_as_data_what_became_of_each_config() {
    let s = scratch();
    let shell = data_dir(&s, "shell");
    let config = config_inside(&s, Some(&shell));
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let iss = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/installer/windows/Geniuz.iss")).unwrap();
    for (was, state, added) in [
        (r#"{"mcpServers":{}}"#, "written", true),
        (r#"{"mcpServers":{"geniuz":{"command":"wsl","args":["geniuz","mcp","serve"]}}}"#, "leads_elsewhere", false),
        ("{ not settings", "not_added", false),
        // A name made to look like an answer is said with its quotes escaped, and passes for nothing.
        (r#"{"mcpServers":{"geniuz":{"command":"\"state\": \"written\""}}}"#, "leads_elsewhere", false),
    ] {
        std::fs::write(&config, was).unwrap();
        let run = geniuz(&s, Some(&shell), &["mcp", "install", "--json"]);
        let said = String::from_utf8_lossy(&run.stdout).into_owned();
        let v: serde_json::Value = serde_json::from_str(&said).unwrap_or_else(|e| panic!("{e}: {said}"));
        assert_eq!((run.status.success(), &v["ok"]), (added, &added.into()), "{said}");
        assert_eq!((&v["configs"][0]["state"], v["configs"][0]["why"].is_string()), (&state.into(), !added), "{said}");
        assert_eq!(v["configs"][0]["config"], config.display().to_string());
        let looked_for = format!("\"state\": \"{state}\"");
        assert!(iss.contains(&looked_for) && said.contains(&looked_for), "{looked_for}");
        for other in ["written", "leads_elsewhere", "not_added"].iter().filter(|o| **o != state) {
            assert!(!said.contains(&format!("\"state\": \"{other}\"")), "{other}: {said}");
        }
        assert_eq!(std::fs::read_to_string(&config).unwrap() == was, !added);
    }
}
